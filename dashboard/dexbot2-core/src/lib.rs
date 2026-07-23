//! UI-agnostic core for the DEXBot2 dashboard.
//!
//! This crate contains the logic shared by every dashboard frontend (TUI, web,
//! Electron): reading bot/PM2/log state into a serializable [`state::Snapshot`]
//! and executing the curated `scripts/` catalog with risk-level enforcement.
//! It contains no trading logic and never mutates core trading state directly.
//!
//! # Repository root
//!
//! All functions take an explicit `repo_root` — the DEXBot2 repository root
//! containing `profiles/` and `scripts/`. Nothing depends on the process
//! working directory.
//!
//! # Confirmation enforcement
//!
//! [`actions::DashboardAction::execute`] refuses to run `confirm`-level
//! actions without [`actions::Confirmation::Confirmed`] and `danger`-level
//! actions without a matching [`actions::Confirmation::DangerToken`]
//! (the token is [`actions::DANGER_TOKEN`], `"DELETE"`). A frontend that
//! forgets to build a confirmation flow gets a
//! [`actions::ConfirmationRequired`] error instead of a silent destructive
//! run. Frontends must collect the confirmation from a real user interaction
//! — never auto-fill the token programmatically.
//!
//! # Blocking behavior
//!
//! Every call in this crate is **blocking**: [`state::load_snapshot`] shells
//! out to `pm2 jlist` and reads files synchronously, and
//! [`actions::DashboardAction::execute`] waits for the launched script to
//! exit before returning its captured output. When calling from an async
//! runtime (e.g. a web service on tokio), wrap calls in
//! `tokio::task::spawn_blocking` or an equivalent offloading mechanism.
//! Streaming stdout/stderr while a script runs is not implemented yet.

pub mod actions;
pub mod grid;
pub mod state;

pub use actions::{
    dashboard_actions, Confirmation, ConfirmationRequired, DashboardAction, Risk, DANGER_TOKEN,
};
pub use state::{load_snapshot, BotStatus, Snapshot};
