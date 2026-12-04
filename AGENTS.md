# Agent Instructions

This project uses [egui](https://egui.rs) (through `eframe`) for its user interface.
Development happens inside WSL (Windows Subsystem for Linux).
Where this file and the code disagree, trust the code, and update this file.

## Build and Run

```sh
cargo build
cargo run
```

## Working on the UI

- `cargo run` is the live preview; the window is the app.
- Look at a render before you call UI work done: run the app and take a screenshot, or run the
  headless UI tests in `src/ui/mod.rs` which drive the real layout.
- When the UI changes visibly, update the screenshots in `README.md` if it has any.
- Run `cargo fmt --all` before committing.

## Agent skills

### Issue tracker

Issues live in this repo's GitHub Issues, managed with the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five canonical triage roles map to labels of the same name. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
