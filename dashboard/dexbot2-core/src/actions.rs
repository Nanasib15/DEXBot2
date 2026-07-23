use std::{
    fmt,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

/// Token a user must type to authorize a [`Risk::Danger`] action.
pub const DANGER_TOKEN: &str = "DELETE";

/// Environment variable to force a specific `bash.exe` on Windows, for
/// non-standard installs the built-in search misses.
pub const BASH_OVERRIDE_ENV: &str = "DEXBOT2_BASH";

/// Resolve the interpreter for a catalog command.
///
/// `node` and other PATH-resolved tools are returned unchanged. `bash` is the
/// problem case on Windows: the first `bash` on PATH is usually
/// `C:\Windows\System32\bash.exe`, the WSL relay, which fails with a raw
/// `execvpe(/bin/bash)` error when no usable WSL distro is installed. We
/// resolve a real (Git for Windows) bash instead. On non-Windows, PATH `bash`
/// is correct and returned as-is.
fn resolve_command(command: &str) -> Result<PathBuf> {
    if command != "bash" || !cfg!(windows) {
        return Ok(PathBuf::from(command));
    }
    find_windows_bash().ok_or_else(|| {
        anyhow!(
            "bash not found. Install Git for Windows (provides bash.exe), \
             or set {BASH_OVERRIDE_ENV} to a working bash.exe. \
             The Windows System32 bash.exe (WSL relay) is skipped on purpose."
        )
    })
}

/// Search for a usable Windows bash, skipping the System32 WSL relay.
#[cfg(windows)]
fn find_windows_bash() -> Option<PathBuf> {
    // 1. Explicit override wins.
    if let Some(path) = std::env::var_os(BASH_OVERRIDE_ENV) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }

    // 2. Standard Git for Windows locations. `bin\bash.exe` is the launcher
    //    wrapper (preferred); `usr\bin\bash.exe` is the raw binary.
    let mut roots: Vec<PathBuf> = Vec::new();
    for env_key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(dir) = std::env::var_os(env_key) {
            roots.push(PathBuf::from(dir).join("Git"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("Programs").join("Git"));
    }
    for root in &roots {
        for rel in ["bin\\bash.exe", "usr\\bin\\bash.exe"] {
            let candidate = root.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // 3. PATH search, explicitly skipping the System32 WSL relay.
    if let Some(path_var) = std::env::var_os("PATH") {
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        let wsl_relay = system_root.join("System32").join("bash.exe");
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("bash.exe");
            if candidate.is_file() && !paths_equal(&candidate, &wsl_relay) {
                return Some(candidate);
            }
        }
    }

    None
}

/// Case-insensitive path comparison for the System32-relay skip. Uses
/// canonicalization when possible, falling back to a lowercased string compare.
#[cfg(windows)]
fn paths_equal(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => {
            let norm = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
            norm(a) == norm(b)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Safe,
    Confirm,
    Danger,
}

impl Risk {
    pub fn label(self) -> &'static str {
        match self {
            Risk::Safe => "safe",
            Risk::Confirm => "confirm",
            Risk::Danger => "danger",
        }
    }
}

/// Proof of user consent passed to [`DashboardAction::execute`].
///
/// Frontends must obtain this from a real user interaction (a y/n prompt, a
/// typed token field). Constructing `Confirmed`/`DangerToken` without asking
/// the user defeats the safety model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confirmation {
    /// No confirmation collected. Only [`Risk::Safe`] actions run.
    None,
    /// The user explicitly answered yes. Unlocks [`Risk::Confirm`] actions.
    Confirmed,
    /// The user typed a token. Unlocks [`Risk::Danger`] (and lower) actions
    /// when the token matches [`DANGER_TOKEN`] exactly.
    DangerToken(String),
}

/// Error returned when an action's risk level is not covered by the supplied
/// [`Confirmation`]. Downcast from `anyhow::Error` to detect it:
///
/// ```ignore
/// if err.downcast_ref::<ConfirmationRequired>().is_some() { /* ask the user */ }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationRequired {
    pub action: &'static str,
    pub risk: Risk,
}

impl fmt::Display for ConfirmationRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.risk {
            Risk::Danger => write!(
                f,
                "action '{}' is risk level '{}': it requires the user to type the {DANGER_TOKEN} token",
                self.action,
                self.risk.label()
            ),
            _ => write!(
                f,
                "action '{}' is risk level '{}': it requires explicit user confirmation",
                self.action,
                self.risk.label()
            ),
        }
    }
}

impl std::error::Error for ConfirmationRequired {}

#[derive(Clone, Debug, Serialize)]
pub struct DashboardAction {
    pub name: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    pub risk: Risk,
}

impl DashboardAction {
    fn confirmation_satisfied(&self, confirmation: &Confirmation) -> bool {
        match self.risk {
            Risk::Safe => true,
            Risk::Confirm => matches!(confirmation, Confirmation::Confirmed)
                || matches!(confirmation, Confirmation::DangerToken(token) if token == DANGER_TOKEN),
            Risk::Danger => {
                matches!(confirmation, Confirmation::DangerToken(token) if token == DANGER_TOKEN)
            }
        }
    }

    /// Run the action's script from `repo_root` and return its captured
    /// output.
    ///
    /// The `confirmation` must cover the action's [`Risk`] level, otherwise a
    /// [`ConfirmationRequired`] error is returned before anything is spawned.
    ///
    /// **Blocking**: waits for the script to exit; stdout/stderr are only
    /// available after completion. Offload to a blocking thread pool when
    /// called from async code.
    pub fn execute(&self, repo_root: &Path, confirmation: &Confirmation) -> Result<String> {
        if !self.confirmation_satisfied(confirmation) {
            return Err(anyhow!(ConfirmationRequired {
                action: self.name,
                risk: self.risk,
            }));
        }

        let program = resolve_command(self.command)?;
        let output = Command::new(&program)
            .args(self.args)
            .current_dir(repo_root)
            .output()
            .map_err(|e| {
                anyhow!(
                    "[{}] {} could not launch {}: {e}",
                    self.risk.label(),
                    self.name,
                    program.display()
                )
            })?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let risk = self.risk.label();

        if output.status.success() {
            let body = if stdout.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            };
            Ok(format!(
                "[{risk}] {}\n{}",
                self.name,
                body.trim_end_matches('\n')
            ))
        } else {
            Err(anyhow!(
                "[{risk}] {} failed (code {:?})\n{}",
                self.name,
                output.status.code(),
                stderr.trim().trim_end_matches('\n')
            ))
        }
    }
}

pub fn dashboard_actions() -> Vec<DashboardAction> {
    vec![
        DashboardAction {
            name: "Check Update Status",
            command: "bash",
            args: &["scripts/check-update.sh"],
            risk: Risk::Safe,
        },
        DashboardAction {
            name: "Validate Bots Config",
            command: "node",
            args: &["scripts/validate_bots.js"],
            risk: Risk::Safe,
        },
        DashboardAction {
            name: "Analyze Orders",
            command: "node",
            args: &["scripts/analyze-orders.js"],
            risk: Risk::Safe,
        },
        DashboardAction {
            name: "Analyze Repo",
            command: "node",
            args: &["scripts/analyze-git.js"],
            risk: Risk::Safe,
        },
        DashboardAction {
            name: "Create Bot Symlinks",
            command: "bash",
            args: &["scripts/create-bot-symlinks.sh"],
            risk: Risk::Confirm,
        },
        // Danger actions use the scripts/panel/ variants: same deletion logic
        // as scripts/*.sh but without the interactive `read -p` prompt, which
        // would abort under the dashboard's non-interactive spawn. Confirmation
        // is already enforced here via the DELETE token (see Confirmation).
        DashboardAction {
            name: "Clear Logs",
            command: "bash",
            args: &["scripts/panel/clear-logs.sh"],
            risk: Risk::Danger,
        },
        DashboardAction {
            name: "Clear Orders",
            command: "bash",
            args: &["scripts/panel/clear-orders.sh"],
            risk: Risk::Danger,
        },
        DashboardAction {
            name: "Clear All",
            command: "bash",
            args: &["scripts/panel/clear-all.sh"],
            risk: Risk::Danger,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    /// Command that cannot exist: spawning it fails with an io error, which
    /// lets tests distinguish "gate blocked" (ConfirmationRequired) from
    /// "gate passed but spawn failed" (io error) without running anything.
    fn test_action(risk: Risk) -> DashboardAction {
        DashboardAction {
            name: "test-action",
            command: "dexbot2-core-nonexistent-command",
            args: &[],
            risk,
        }
    }

    fn is_gate_error(err: &anyhow::Error) -> bool {
        err.downcast_ref::<ConfirmationRequired>().is_some()
    }

    #[test]
    fn safe_action_runs_without_confirmation() {
        let err = test_action(Risk::Safe)
            .execute(&env::temp_dir(), &Confirmation::None)
            .unwrap_err();
        // Gate passed; failure is the missing command, not a confirmation error.
        assert!(!is_gate_error(&err));
    }

    #[test]
    fn confirm_action_blocked_without_confirmation() {
        let err = test_action(Risk::Confirm)
            .execute(&env::temp_dir(), &Confirmation::None)
            .unwrap_err();
        assert!(is_gate_error(&err));
    }

    #[test]
    fn confirm_action_unlocked_by_confirmed() {
        let err = test_action(Risk::Confirm)
            .execute(&env::temp_dir(), &Confirmation::Confirmed)
            .unwrap_err();
        assert!(!is_gate_error(&err));
    }

    #[test]
    fn danger_action_blocked_without_exact_token() {
        let action = test_action(Risk::Danger);
        let rejected = [
            Confirmation::None,
            Confirmation::Confirmed,
            Confirmation::DangerToken(String::from("delete")),
            Confirmation::DangerToken(String::from("WRONG")),
            Confirmation::DangerToken(String::new()),
        ];
        for confirmation in rejected {
            let err = action
                .execute(&env::temp_dir(), &confirmation)
                .unwrap_err();
            assert!(
                is_gate_error(&err),
                "expected confirmation gate for {confirmation:?}"
            );
        }
    }

    #[test]
    fn danger_action_unlocked_by_exact_token() {
        let err = test_action(Risk::Danger)
            .execute(
                &env::temp_dir(),
                &Confirmation::DangerToken(String::from(DANGER_TOKEN)),
            )
            .unwrap_err();
        assert!(!is_gate_error(&err));
    }

    #[test]
    fn catalog_marks_cleanup_scripts_as_danger() {
        let actions = dashboard_actions();
        for name in ["Clear Logs", "Clear Orders", "Clear All"] {
            let action = actions
                .iter()
                .find(|action| action.name == name)
                .expect("cleanup action present in catalog");
            assert_eq!(action.risk, Risk::Danger, "{name} must stay danger-level");
        }
    }

    #[test]
    fn danger_cleanup_uses_noninteractive_panel_scripts() {
        // The interactive scripts/*.sh self-cancel at their `read -p` prompt
        // under non-interactive spawn; the catalog must point at the panel
        // variants so the confirmed action actually runs to completion.
        let actions = dashboard_actions();
        for name in ["Clear Logs", "Clear Orders", "Clear All"] {
            let action = actions.iter().find(|a| a.name == name).unwrap();
            let script = action.args.last().copied().unwrap_or("");
            assert!(
                script.starts_with("scripts/panel/"),
                "{name} must launch a scripts/panel/ script, got {script}"
            );
        }
    }

    #[test]
    fn confirmation_required_error_mentions_token_for_danger() {
        let err = test_action(Risk::Danger)
            .execute(&env::temp_dir(), &Confirmation::None)
            .unwrap_err();
        assert!(err.to_string().contains(DANGER_TOKEN));
    }

    #[test]
    fn non_bash_command_resolves_unchanged() {
        // node/other tools resolve via PATH exactly as written, on every OS.
        let resolved = resolve_command("node").unwrap();
        assert_eq!(resolved, PathBuf::from("node"));
    }

    #[test]
    #[cfg(not(windows))]
    fn bash_resolves_to_path_bash_off_windows() {
        assert_eq!(resolve_command("bash").unwrap(), PathBuf::from("bash"));
    }

    #[test]
    #[cfg(windows)]
    fn bash_resolves_to_real_bash_not_system32() {
        // On a machine with Git for Windows this finds a real bash; if none is
        // installed, resolution must error clearly rather than silently pick
        // the System32 WSL relay.
        match resolve_command("bash") {
            Ok(path) => {
                let lower = path.to_string_lossy().to_lowercase().replace('/', "\\");
                assert!(
                    !lower.ends_with("system32\\bash.exe"),
                    "resolved bash must not be the System32 WSL relay: {lower}"
                );
                assert!(path.is_file(), "resolved bash must exist: {lower}");
            }
            Err(err) => {
                let msg = err.to_string();
                assert!(msg.contains(BASH_OVERRIDE_ENV));
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn bash_override_env_is_honored() {
        // A file that exists but is not bash still proves the override path is
        // taken (we only check resolution, not execution here).
        let fake = env::temp_dir().join(format!("dexbot2-fake-bash-{}.exe", std::process::id()));
        std::fs::write(&fake, b"not a real bash").unwrap();
        // SAFETY: single-threaded test process; set then restore.
        std::env::set_var(BASH_OVERRIDE_ENV, &fake);
        let resolved = resolve_command("bash").unwrap();
        std::env::remove_var(BASH_OVERRIDE_ENV);
        let _ = std::fs::remove_file(&fake);
        assert_eq!(resolved, fake);
    }
}
