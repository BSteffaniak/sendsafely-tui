# AGENTS.md

Required workflow and conventions for coding agents in this repo.

## User Overrides

These are default conventions. A direct, explicit user instruction may change
or waive them within the scope the user authorizes.

## Toolchain (REQUIRED)

`flake.lock` owns the Rust version. Run commands inside `nix develop` (or the
direnv shell).

## Upstream Crates (REQUIRED)

- `sendsafely` follows sendsafely-rs git `master` (Cargo.lock pins the revision). To co-develop, temporarily add a `[patch."https://github.com/BSteffaniak/sendsafely-rs"]` entry pointing at `../sendsafely-rs/packages/sendsafely`, and never commit it.
- `bmux_*`, `switchy_*`, and `sshenv_vault` follow their git `master` branches (Cargo.lock pins revisions).
- Generic improvements belong upstream (SDK features in sendsafely-rs, TUI primitives in bmux), not as local workarounds.
- NEVER commit, stash, or reset in upstream repositories; leave edits uncommitted for the maintainer.

## Architecture Boundaries (REQUIRED)

| Crate | Owns | Must not |
|---|---|---|
| `sendsafely_tui_config_models` | config types | do I/O |
| `sendsafely_tui_config` | config file I/O | touch secrets |
| `sendsafely_tui_secrets` | keychain / vault / env stores | log or print secrets |
| `sendsafely_tui_theme` | palettes and styles | depend on app state |
| `sendsafely_tui_engine` | sessions, login, devices, package refs, downloads, pop, zipping | render anything |
| `sendsafely_tui_app` | TUI state, update, views, runtime loop | await network/crypto in `update` (use runtime commands) |
| `sendsafely_tui_cli` | clap, dispatch, inline output | contain business logic that the TUI also needs (put it in the engine) |
| `ssafe` | `main()` only | anything else |

- The TUI runs on switchy's native executor (bmux's runtime); never introduce Tokio.
- Views are pure functions of `App`; layout facts written back (e.g. `viewport_rows`) are the only exception.
- Every theme must pass the contrast test in `sendsafely_tui_theme`.

## Code Conventions (REQUIRED)

Every crate root starts with:

```rust
#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]
```

- `fail-on-warnings` propagates to internal and upstream dependencies.
- No crate-level allows; item-level `#[allow]` needs a comment.
- `BTreeMap`/`BTreeSet` only. `thiserror` in libraries, `anyhow` in the CLI.
- Secrets use zeroizing types with redacted `Debug`.

## Required Checks

1. `cargo clippy --workspace --all-targets -- -D warnings`
2. `cargo nextest run --no-fail-fast`
3. `cargo fmt --all -- --check`
4. `taplo fmt --check`
5. `cargo machete --with-metadata`
6. `bash scripts/check-workspace-dependencies.sh`
7. `cargo deny check`

Report as `command - PASS/FAIL`. For UI changes, also run the `preview`
test and look at the frames.
