# Audit notes

- 2026-11-26 polish pass: baseline `fb54db4` (0.1.16). Checks: `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace` (207 + 455 passed, Trash tests
  ignored), `node --test ui/` (237 passed). No baseline failures.
- 2026-12-31 polish pass (native UI): baseline `24778da` (0.1.43, unreleased), clean tree.
  Checks: `cargo clippy --workspace --all-targets` clean; `cargo test --workspace`: core 497,
  backend 229, ui-model 269, native 48 and smaller crates passed (ignored: Trash and other tests
  that touch the real system); `node --test ui/*.test.mjs` 255 passed. No baseline failures.
  Scope: the native Slint crate and what it calls; three independent read-only reviews (native
  core files, native dialogs, docs against the native build) plus a lead check of dependencies,
  dead code and the font install path.
