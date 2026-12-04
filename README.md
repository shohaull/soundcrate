# SoundCrate

A local-first desktop soundboard built with Rust and [Slint](https://slint.dev). SoundCrate keeps
your audio files where they are and stores its Crate metadata locally.

[![CI](https://github.com/shohaull/soundcrate/actions/workflows/ci.yml/badge.svg)](https://github.com/shohaull/soundcrate/actions/workflows/ci.yml)
## Build and run

```sh
cargo build
cargo run
```

## Continuous integration and releases

Pull requests and pushes to `main` run formatting, Clippy, tests, and an optimized build on Linux
and Windows. Pushing a version tag such as `v0.1.0` publishes native archives and SHA-256 checksums
to GitHub Releases. See [the release guide](docs/releasing.md) for the exact process.

## License

MIT — see [LICENSE](LICENSE).
