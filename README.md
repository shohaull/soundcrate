# SoundCrate

A local-first desktop soundboard built in Rust with [egui](https://egui.rs). Your audio files stay
where they are; SoundCrate keeps a small JSON **Crate** that points at them.

[![CI](https://github.com/shohaull/soundcrate/actions/workflows/ci.yml/badge.svg)](https://github.com/shohaull/soundcrate/actions/workflows/ci.yml)

## What it does

- **Play** a **Sound** by double-clicking it, or select it and press Enter. Space pauses, Escape
  stops.
- **Add** files with the picker or by dropping them on the window; dropping a folder scans it for
  audio.
- **Search** by title or file name.
- Strictly **monophonic** playback: triggering a **Sound** restarts it from the first sample.
- Seek bar, output-device picker, master volume, and mute.
- A **Sound** whose file disappears stays in the **Crate**, marked in red, with **Relocate** to
  point it at a new file without losing its title, duration or categories.
- WAV, MP3, OGG, FLAC and M4A decode through [Symphonia](https://github.com/pdeljanov/symphonia),
  so no external FFmpeg install is needed.

This is milestone 1: **Monitor**, i.e. local playback of triggered **Sounds**. The **Voice Mix**
(live mic plus **Sound**), nested **Category** editing, per-**Sound** gain and global hotkeys come
later. See [GLOSSARY.md](GLOSSARY.md) for the vocabulary and
[docs/design-tokens.md](docs/design-tokens.md) for the visual system.

## Build and run

`cpal` needs the system audio headers to build. On Linux that means ALSA:

```sh
# Debian/Ubuntu
sudo apt install libasound2-dev
# Fedora
sudo dnf install alsa-lib-devel
# Arch
sudo pacman -S alsa-lib
```

Then:

```sh
cargo build
cargo run
```

On Windows, build with the MSVC toolchain (`cargo run`); no extra system packages are required.

## Project layout

| Path | What lives there |
| --- | --- |
| `src/crate_store.rs` | The **Crate** domain model and JSON persistence. No UI or audio code. |
| `src/audio/decoder.rs` | Symphonia probing and decoding. |
| `src/audio/engine.rs` | The **Monitor** output engine on top of `cpal`. |
| `src/audio/resampler.rs` | Sample-rate conversion for the output device. |
| `src/library.rs` | The **Crate** plus filesystem operations (add, rename, relocate, remove). UI-free. |
| `src/ui/` | The window: `theme.rs`, hand-drawn `widgets.rs`, and the layout in `mod.rs`. |

## Tests

```sh
cargo test
```

Besides the domain and audio tests, the UI has headless tests that drive the real layout with
synthetic pointer/keyboard events on a bare `egui::Context` — typing in search, selecting and
deleting rows, the rename dialog, the volume slider, and the missing-file banner.

## Continuous integration and releases

Pull requests and pushes to `main` run formatting, Clippy, tests, and an optimized build on Linux
and Windows. Pushing a version tag such as `v0.1.0` publishes native archives and SHA-256 checksums
to GitHub Releases. See [the release guide](docs/releasing.md) for the exact process.

## License

MIT — see [LICENSE](LICENSE).
