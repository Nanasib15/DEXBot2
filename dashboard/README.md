# DEXBot2 Dashboard (Quick Ops)

Terminal dashboard for DEXBot2 (`ratatui` + `crossterm`) with live bot status, PM2 state, log tails, and script actions.

## Layout

The dashboard is split into three crates:

- **`dexbot2-core/`** — UI-agnostic library: reads bot/PM2/log state into a
  serializable `Snapshot`, parses persisted grids (`profiles/orders/*.json`)
  into `GridSnapshot`s, and executes the curated `scripts/` catalog with
  risk-level enforcement. Reusable as the backend for any frontend without
  duplicating state-reading logic.
- **the root package (this TUI)** — `ratatui`/`crossterm` frontend on top of
  `dexbot2-core`.
- **`dexbot2-webd/`** — local web operator panel (axum, binds 127.0.0.1
  only). Serves an embedded frontend whose main view is the live price
  ladder: sell tiers above, the spread band with `boundaryIdx` and grid mid
  in the middle, buy tiers below; ACTIVE slots draw solid bars, VIRTUAL
  hollow, PARTIAL carry an amber notch. Script actions use the same
  `Confirmation` gate as the TUI (danger requires the typed `DELETE` token;
  the server answers `428` if the gate is not satisfied).

Run the web panel from the DEXBot2 repo root:

```bash
cargo run --manifest-path dashboard/Cargo.toml -p dexbot2-webd
```

Optional args: `dexbot2-webd [repo_root] [port]` (default port 8722). Like
the TUI it is read-mostly and sidecar-safe: it only reads `profiles/` and
runs the curated scripts.

Notes for frontend authors building on `dexbot2-core`:

- All calls take an explicit `repo_root` (the DEXBot2 checkout containing
  `profiles/` and `scripts/`); nothing depends on the working directory.
- `confirm`/`danger` actions **cannot run** without a `Confirmation` value
  (`Confirmed`, or the typed `DELETE` token for `danger`) — the library
  returns a `ConfirmationRequired` error instead of executing silently.
  Collect the confirmation from a real user interaction.
- All calls are **blocking** (they spawn processes and wait); wrap them in
  `spawn_blocking` or similar when calling from an async runtime.
- On Windows the catalog's `bash` scripts are launched through Git for
  Windows' `bash.exe` (the System32 WSL relay is skipped). Set `DEXBOT2_BASH`
  to override the resolved path.
- The `danger` cleanup actions run the non-interactive **`scripts/panel/`**
  variants (`clear-orders.sh`, `clear-logs.sh`, `clear-all.sh`), not the
  interactive `scripts/*.sh`. The originals carry their own `read -p` y/n
  prompt, which aborts under a non-interactive spawn; the panel variants drop
  the prompt because the dashboard already gated on the typed `DELETE` token.
  The interactive originals are unchanged for terminal use.

## Run

```bash
cargo run --manifest-path dashboard/Cargo.toml
```

```bash
cargo check --manifest-path dashboard/Cargo.toml
```

## Test

```bash
cargo test --manifest-path dashboard/Cargo.toml --workspace
```

## Keys

- `q` quit
- `r` refresh
- `Tab` / `Left` / `Right` switch tabs
- `j` / `k` move selection
- `x` run selected script action

## Action Safety

- `safe`: run immediately
- `confirm`: `y` to run, `n`/`Esc` cancel
- `danger`: type `DELETE` + `Enter`

## Included Actions

- `scripts/check-update.sh`
- `scripts/validate_bots.js`
- `scripts/analyze-orders.js`
- `scripts/analyze-git.js`
- `scripts/create-bot-symlinks.sh`
- `scripts/clear-logs.sh`
- `scripts/clear-orders.sh`
- `scripts/clear-all.sh`

## Excluded by Design

- `scripts/ptest.sh`
- `scripts/pdev.sh`
- `scripts/pmain.sh`

## Data Sources

- `profiles/bots.json`
- `profiles/logs/*.log`
- `pm2 jlist`

If PM2 is not available, dashboard still runs and marks PM2 as offline.

Full scope/spec: `tui_dashboard_spec.md`.
