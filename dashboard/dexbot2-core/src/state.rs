use std::{collections::HashMap, fs, path::Path, process::Command};

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub bots: Vec<BotStatus>,
    pub warnings: usize,
    pub pm2_online: bool,
    pub pm2_processes: usize,
    pub alerts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotStatus {
    pub name: String,
    pub pair: String,
    pub active: bool,
    pub dry_run: bool,
    pub runtime_status: String,
    pub log_path: Option<String>,
    pub log_tail: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct BotsFile {
    #[serde(default)]
    bots: Vec<BotEntry>,
}

#[derive(Debug, Deserialize)]
struct BotEntry {
    name: Option<String>,
    #[serde(default)]
    #[serde(rename = "assetA")]
    asset_a: String,
    #[serde(default)]
    #[serde(rename = "assetB")]
    asset_b: String,
    active: Option<bool>,
    #[serde(rename = "dryRun")]
    dry_run: Option<bool>,
}

/// Load a status snapshot from the DEXBot2 repository at `repo_root`.
///
/// Reads `profiles/bots.json`, tails `profiles/logs/*.log`, and queries
/// `pm2 jlist` for runtime state.
///
/// **Blocking**: spawns `pm2` and waits for it, and reads log files
/// synchronously. Offload to a blocking thread pool when called from async
/// code.
pub fn load_snapshot(repo_root: &Path) -> Result<Snapshot> {
    let bots_path = repo_root.join("profiles/bots.json");
    let mut bots = Vec::new();
    let mut warnings = 0;
    let mut alerts = Vec::new();

    let (pm2_map, pm2_online) = load_pm2_status(repo_root);
    let pm2_processes = pm2_map.len();
    if !pm2_online {
        warnings += 1;
        alerts.push(String::from("PM2 unavailable (pm2 jlist failed or not installed)."));
    }

    if bots_path.exists() {
        let raw = fs::read_to_string(&bots_path)?;
        let parsed: BotsFile = serde_json::from_str(&raw).unwrap_or_else(|_| BotsFile { bots: vec![] });

        for (index, entry) in parsed.bots.iter().enumerate() {
            let name = entry
                .name
                .clone()
                .unwrap_or_else(|| format!("bot-{}", index + 1));
            let pair = if entry.asset_a.is_empty() || entry.asset_b.is_empty() {
                warnings += 1;
                String::from("?/ ?")
            } else {
                format!("{}/{}", entry.asset_a, entry.asset_b)
            };

            let active = entry.active.unwrap_or(true);
            let runtime_status = if let Some(status) = pm2_map.get(&name) {
                status.clone()
            } else if active {
                String::from("not-running")
            } else {
                String::from("disabled")
            };

            let log_path = resolve_bot_log_path(repo_root, &name);
            let log_tail = log_path
                .as_ref()
                .map(|p| tail_lines(Path::new(p), 10))
                .unwrap_or_default();

            if log_tail.iter().any(|line| has_error_marker(line)) {
                warnings += 1;
                alerts.push(format!("{name}: error/warn marker found in recent log lines."));
            }

            bots.push(BotStatus {
                name,
                pair,
                active,
                dry_run: entry.dry_run.unwrap_or(false),
                runtime_status,
                log_path,
                log_tail,
            });
        }
    } else {
        warnings += 1;
        alerts.push(String::from("profiles/bots.json not found."));
    }

    Ok(Snapshot {
        bots,
        warnings,
        pm2_online,
        pm2_processes,
        alerts,
    })
}

fn load_pm2_status(repo_root: &Path) -> (HashMap<String, String>, bool) {
    let output = Command::new("pm2")
        .arg("jlist")
        .current_dir(repo_root)
        .output();
    let Ok(output) = output else {
        return (HashMap::new(), false);
    };
    if !output.status.success() {
        return (HashMap::new(), false);
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let json_start = text.find('[').unwrap_or(0);
    let payload = &text[json_start..];
    let parsed = serde_json::from_str::<serde_json::Value>(payload);
    let Ok(value) = parsed else {
        return (HashMap::new(), false);
    };

    let Some(items) = value.as_array() else {
        return (HashMap::new(), false);
    };

    let mut map = HashMap::new();
    for item in items {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if name.is_empty() {
            continue;
        }
        let status = item
            .get("pm2_env")
            .and_then(|env| env.get("status"))
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        map.insert(name, status);
    }
    (map, true)
}

fn resolve_bot_log_path(repo_root: &Path, bot_name: &str) -> Option<String> {
    let direct = repo_root.join(format!("profiles/logs/{bot_name}.log"));
    if direct.exists() {
        return Some(direct.to_string_lossy().to_string());
    }

    let logs_dir = repo_root.join("profiles/logs");
    if !logs_dir.exists() {
        return None;
    }

    let mut candidates = fs::read_dir(logs_dir)
        .ok()?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .map(|ext| ext == "log")
                .unwrap_or(false)
        })
        .collect::<Vec<_>>();

    candidates.sort_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok());

    candidates
        .into_iter()
        .rev()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .contains(&bot_name.to_lowercase())
        })
        .map(|entry| entry.path().to_string_lossy().to_string())
}

fn tail_lines(path: &Path, max_lines: usize) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return vec![];
    };
    let mut lines = raw
        .lines()
        .rev()
        .take(max_lines)
        .map(str::to_string)
        .collect::<Vec<_>>();
    lines.reverse();
    lines
}

fn has_error_marker(line: &str) -> bool {
    let upper = line.to_ascii_uppercase();
    upper.contains("ERROR") || upper.contains("WARN") || upper.contains("FATAL")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, path::PathBuf};

    fn fixture_root(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "dexbot2-core-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("profiles")).unwrap();
        dir
    }

    #[test]
    fn parses_bots_json_into_snapshot() {
        let root = fixture_root("parse");
        fs::write(
            root.join("profiles/bots.json"),
            r#"{"bots":[
                {"name":"alpha","assetA":"BTS","assetB":"HONEST.USD","active":true},
                {"assetA":"BTS","assetB":"HONEST.BTC","active":false}
            ]}"#,
        )
        .unwrap();

        let snapshot = load_snapshot(&root).unwrap();

        assert_eq!(snapshot.bots.len(), 2);
        assert_eq!(snapshot.bots[0].name, "alpha");
        assert_eq!(snapshot.bots[0].pair, "BTS/HONEST.USD");
        assert!(snapshot.bots[0].active);
        // Unnamed entry falls back to positional name.
        assert_eq!(snapshot.bots[1].name, "bot-2");
        assert_eq!(snapshot.bots[1].pair, "BTS/HONEST.BTC");
        assert!(!snapshot.bots[1].active);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_bots_file_reports_alert() {
        let root = fixture_root("missing");

        let snapshot = load_snapshot(&root).unwrap();

        assert!(snapshot.bots.is_empty());
        assert!(snapshot
            .alerts
            .iter()
            .any(|alert| alert.contains("bots.json")));
        assert!(snapshot.warnings >= 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incomplete_pair_counts_as_warning() {
        let root = fixture_root("pair");
        fs::write(
            root.join("profiles/bots.json"),
            r#"{"bots":[{"name":"broken","assetA":"BTS","assetB":""}]}"#,
        )
        .unwrap();

        let snapshot = load_snapshot(&root).unwrap();

        assert_eq!(snapshot.bots[0].pair, "?/ ?");
        assert!(snapshot.warnings >= 1);
        // `active` missing defaults to true.
        assert!(snapshot.bots[0].active);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshot_serializes_to_json() {
        let root = fixture_root("serialize");
        fs::write(
            root.join("profiles/bots.json"),
            r#"{"bots":[{"name":"alpha","assetA":"BTS","assetB":"HONEST.USD"}]}"#,
        )
        .unwrap();

        let snapshot = load_snapshot(&root).unwrap();
        let json = serde_json::to_string(&snapshot).unwrap();

        assert!(json.contains("\"bots\""));
        assert!(json.contains("\"alpha\""));
        let roundtrip: Snapshot = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip.bots.len(), snapshot.bots.len());

        let _ = fs::remove_dir_all(&root);
    }
}
