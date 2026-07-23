//! Read-only access to persisted grid snapshots (`profiles/orders/<botKey>.json`).
//!
//! DEXBot2 persists its master grid after every confirmed blockchain commit
//! (see `modules/account_orders.js::storeMasterGrid`). This module parses those
//! files into a serializable [`GridSnapshot`] for frontends. It never touches
//! the chain and never writes — the persisted file is the single source the
//! dashboard reads, exactly like the bot itself does on startup.

use std::{fs, path::Path};

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Grid slot side, mirroring `ORDER_TYPES` in `modules/constants.js`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotSide {
    Buy,
    Sell,
    /// Spread-zone placeholder (includes fully filled orders converted back).
    Spread,
}

/// Slot lifecycle state, mirroring `ORDER_STATES` in `modules/constants.js`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotState {
    /// Planned only; no on-chain presence.
    Virtual,
    /// On-chain with an orderId.
    Active,
    /// On-chain, partially filled.
    Partial,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GridSlot {
    pub id: Option<String>,
    pub side: SlotSide,
    pub state: SlotState,
    pub price: f64,
    pub size: f64,
    /// On-chain order id (`1.7.x`); `None` when the slot is not on chain.
    pub order_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GridSnapshot {
    pub bot_key: String,
    pub name: Option<String>,
    /// `assetA/assetB` from persisted meta, when known.
    pub pair: Option<String>,
    pub active: bool,
    pub boundary_idx: Option<i64>,
    pub bts_fees_owed: f64,
    /// From the persisted debug config; drives the spread-band label.
    pub target_spread_percent: Option<f64>,
    pub increment_percent: Option<f64>,
    pub last_updated: Option<String>,
    /// Slots sorted by price descending: sell tiers first, buy tiers last —
    /// the natural reading order of a price ladder.
    pub slots: Vec<GridSlot>,
}

// --- raw file shapes (tolerant: unknown fields ignored) ---

#[derive(Debug, Deserialize)]
struct OrdersFile {
    #[serde(default)]
    bots: std::collections::HashMap<String, RawBotEntry>,
}

#[derive(Debug, Deserialize)]
struct RawBotEntry {
    #[serde(default)]
    meta: Option<RawMeta>,
    #[serde(default)]
    grid: Vec<RawSlot>,
    #[serde(rename = "btsFeesOwed", default)]
    bts_fees_owed: Option<f64>,
    #[serde(rename = "boundaryIdx", default)]
    boundary_idx: Option<i64>,
    #[serde(rename = "debugInputs", default)]
    debug_inputs: Option<serde_json::Value>,
    #[serde(rename = "lastUpdated", default)]
    last_updated: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawMeta {
    name: Option<String>,
    #[serde(rename = "assetA")]
    asset_a: Option<String>,
    #[serde(rename = "assetB")]
    asset_b: Option<String>,
    #[serde(default)]
    active: bool,
}

#[derive(Debug, Deserialize)]
struct RawSlot {
    id: Option<String>,
    #[serde(rename = "type")]
    slot_type: Option<String>,
    state: Option<String>,
    #[serde(default)]
    price: f64,
    #[serde(default)]
    size: f64,
    #[serde(rename = "orderId", default)]
    order_id: Option<String>,
}

/// Replicates `sanitizeKey` from `modules/account_orders.js`, so bot names
/// from `bots.json` can be matched to their `<sanitized>-<index>` file keys.
pub fn sanitize_key(source: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in source.trim().to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch);
        } else {
            pending_dash = true;
        }
    }
    if out.is_empty() {
        String::from("bot")
    } else {
        out
    }
}

fn parse_side(raw: &str) -> Option<SlotSide> {
    match raw {
        "buy" => Some(SlotSide::Buy),
        "sell" => Some(SlotSide::Sell),
        "spread" => Some(SlotSide::Spread),
        _ => None,
    }
}

fn parse_state(raw: &str) -> Option<SlotState> {
    match raw {
        "virtual" => Some(SlotState::Virtual),
        "active" => Some(SlotState::Active),
        "partial" => Some(SlotState::Partial),
        _ => None,
    }
}

fn number_from_config(config: &serde_json::Value, key: &str) -> Option<f64> {
    config.get(key).and_then(|v| v.as_f64())
}

fn snapshot_from_entry(bot_key: &str, entry: RawBotEntry) -> GridSnapshot {
    let (name, pair, active) = match &entry.meta {
        Some(meta) => {
            let pair = match (&meta.asset_a, &meta.asset_b) {
                (Some(a), Some(b)) => Some(format!("{a}/{b}")),
                _ => None,
            };
            (meta.name.clone(), pair, meta.active)
        }
        None => (None, None, false),
    };

    let config = entry
        .debug_inputs
        .as_ref()
        .and_then(|d| d.get("config").cloned())
        .unwrap_or(serde_json::Value::Null);

    let mut slots: Vec<GridSlot> = entry
        .grid
        .into_iter()
        .filter_map(|raw| {
            let side = parse_side(raw.slot_type.as_deref().unwrap_or(""))?;
            // Unknown/missing state on a persisted slot means it is not on
            // chain — treat as VIRTUAL, same as the bot's phantom-order guard.
            let state = raw
                .state
                .as_deref()
                .and_then(parse_state)
                .unwrap_or(SlotState::Virtual);
            Some(GridSlot {
                id: raw.id,
                side,
                state,
                price: raw.price,
                size: raw.size,
                order_id: raw.order_id.filter(|s| !s.is_empty()),
            })
        })
        .collect();
    slots.sort_by(|a, b| {
        b.price
            .partial_cmp(&a.price)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    GridSnapshot {
        bot_key: bot_key.to_string(),
        name,
        pair,
        active,
        boundary_idx: entry.boundary_idx,
        bts_fees_owed: entry.bts_fees_owed.unwrap_or(0.0),
        target_spread_percent: number_from_config(&config, "targetSpreadPercent"),
        increment_percent: number_from_config(&config, "incrementPercent"),
        last_updated: entry.last_updated,
        slots,
    }
}

fn parse_orders_file(path: &Path) -> Option<Vec<GridSnapshot>> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: OrdersFile = serde_json::from_str(&raw).ok()?;
    Some(
        parsed
            .bots
            .into_iter()
            .map(|(key, entry)| snapshot_from_entry(&key, entry))
            .collect(),
    )
}

/// List every persisted grid under `repo_root/profiles/orders`.
///
/// `*.dynamicgrid.json` files (market-adapter snapshots) are skipped — they
/// carry AMA state, not the order grid.
///
/// **Blocking**: reads files synchronously.
pub fn list_grids(repo_root: &Path) -> Result<Vec<GridSnapshot>> {
    let orders_dir = repo_root.join("profiles/orders");
    let mut grids = Vec::new();
    let Ok(entries) = fs::read_dir(&orders_dir) else {
        return Ok(grids); // no orders dir yet: empty, not an error
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_string();
        if !file_name.ends_with(".json") || file_name.ends_with(".dynamicgrid.json") {
            continue;
        }
        if let Some(parsed) = parse_orders_file(&path) {
            grids.extend(parsed);
        }
    }
    grids.sort_by(|a, b| a.bot_key.cmp(&b.bot_key));
    Ok(grids)
}

/// Load the grid for a specific bot key (`profiles/orders/<bot_key>.json`).
///
/// **Blocking**: reads the file synchronously.
pub fn load_grid(repo_root: &Path, bot_key: &str) -> Result<Option<GridSnapshot>> {
    let path = repo_root.join(format!("profiles/orders/{bot_key}.json"));
    if !path.exists() {
        return Ok(None);
    }
    let Some(parsed) = parse_orders_file(&path) else {
        return Ok(None);
    };
    Ok(parsed.into_iter().find(|snapshot| snapshot.bot_key == bot_key))
}

/// Find the grid belonging to a bot from `bots.json` by its display name.
///
/// Bot keys are `<sanitized-name>-<index>`; the index is positional and not
/// stored in `bots.json`, so this matches on persisted `meta.name` first and
/// falls back to the sanitized-name prefix.
pub fn find_grid_for_bot(repo_root: &Path, bot_name: &str) -> Result<Option<GridSnapshot>> {
    let grids = list_grids(repo_root)?;
    let sanitized = sanitize_key(bot_name);
    Ok(grids
        .iter()
        .find(|g| g.name.as_deref() == Some(bot_name))
        .or_else(|| {
            grids.iter().find(|g| {
                g.bot_key
                    .strip_prefix(&sanitized)
                    .map(|rest| rest.starts_with('-') || rest.is_empty())
                    .unwrap_or(false)
            })
        })
        .cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, path::PathBuf};

    const FIXTURE: &str = r#"{
        "bots": {
            "honest-usd-0": {
                "meta": {
                    "key": "honest-usd-0",
                    "name": "HONEST USD",
                    "assetA": "BTS",
                    "assetB": "HONEST.USD",
                    "active": true,
                    "index": 0
                },
                "grid": [
                    {"id": "slot-0", "type": "buy", "state": "active", "price": 95.0, "size": 100.0, "orderId": "1.7.111"},
                    {"id": "slot-1", "type": "buy", "state": "virtual", "price": 96.0, "size": 100.0, "orderId": ""},
                    {"id": "slot-2", "type": "spread", "state": "virtual", "price": 100.0, "size": 0, "orderId": ""},
                    {"id": "slot-3", "type": "sell", "state": "partial", "price": 104.0, "size": 40.0, "orderId": "1.7.222"},
                    {"id": "slot-4", "type": "sell", "state": "active", "price": 105.0, "size": 100.0, "orderId": "1.7.333"}
                ],
                "btsFeesOwed": 1.5,
                "boundaryIdx": 1,
                "debugInputs": {"config": {"targetSpreadPercent": 2.0, "incrementPercent": 0.5}},
                "lastUpdated": "2026-07-23T10:00:00.000Z"
            }
        },
        "lastUpdated": "2026-07-23T10:00:00.000Z"
    }"#;

    fn fixture_root(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "dexbot2-grid-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("profiles/orders")).unwrap();
        fs::write(dir.join("profiles/orders/honest-usd-0.json"), FIXTURE).unwrap();
        // Must be ignored by list_grids:
        fs::write(
            dir.join("profiles/orders/honest-usd-0.dynamicgrid.json"),
            r#"{"amaCenter": 100.0}"#,
        )
        .unwrap();
        dir
    }

    #[test]
    fn parses_persisted_grid() {
        let root = fixture_root("parse");
        let grids = list_grids(&root).unwrap();
        assert_eq!(grids.len(), 1, "dynamicgrid file must be skipped");

        let grid = &grids[0];
        assert_eq!(grid.bot_key, "honest-usd-0");
        assert_eq!(grid.name.as_deref(), Some("HONEST USD"));
        assert_eq!(grid.pair.as_deref(), Some("BTS/HONEST.USD"));
        assert_eq!(grid.boundary_idx, Some(1));
        assert_eq!(grid.target_spread_percent, Some(2.0));
        assert_eq!(grid.slots.len(), 5);

        // Sorted by price descending: sells on top, buys at the bottom.
        assert_eq!(grid.slots[0].price, 105.0);
        assert_eq!(grid.slots[0].side, SlotSide::Sell);
        assert_eq!(grid.slots[1].state, SlotState::Partial);
        assert_eq!(grid.slots[4].side, SlotSide::Buy);
        // Empty orderId string becomes None.
        assert_eq!(grid.slots[3].order_id, None);
        assert_eq!(grid.slots[0].order_id.as_deref(), Some("1.7.333"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_grid_by_bot_name() {
        let root = fixture_root("find");
        let by_name = find_grid_for_bot(&root, "HONEST USD").unwrap();
        assert_eq!(by_name.unwrap().bot_key, "honest-usd-0");
        let missing = find_grid_for_bot(&root, "no such bot").unwrap();
        assert!(missing.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn load_grid_by_key() {
        let root = fixture_root("load");
        let grid = load_grid(&root, "honest-usd-0").unwrap().unwrap();
        assert_eq!(grid.slots.len(), 5);
        assert!(load_grid(&root, "missing-9").unwrap().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sanitize_key_matches_js_behavior() {
        assert_eq!(sanitize_key("HONEST USD"), "honest-usd");
        assert_eq!(sanitize_key("BTS/HONEST.USD"), "bts-honest-usd");
        assert_eq!(sanitize_key("  weird__name!! "), "weird-name");
        assert_eq!(sanitize_key(""), "bot");
    }

    #[test]
    fn grid_serializes_to_json() {
        let root = fixture_root("serialize");
        let grid = load_grid(&root, "honest-usd-0").unwrap().unwrap();
        let json = serde_json::to_string(&grid).unwrap();
        assert!(json.contains("\"side\":\"sell\""));
        assert!(json.contains("\"state\":\"partial\""));
        let _ = fs::remove_dir_all(&root);
    }
}
