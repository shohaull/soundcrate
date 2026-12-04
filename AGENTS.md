# Agent Instructions

This project uses [Slint](https://slint.dev) for its user interface.
Development happens inside WSL (Windows Subsystem for Linux).
Where this file and the code disagree, trust the code, and update this file.

## Build and Run

```sh
cargo build
cargo run
```

## Working on the UI

- Check `.slint` changes without a full build with `slint-viewer --check .`.
- Look at a render before you call UI work done:
  use the plugin's preview, or a screenshot of the live-preview application.
- When the UI changes visibly, update the screenshots in `README.md`.
- Format changed `.slint` files with `slint-lsp format -i <file>`.
