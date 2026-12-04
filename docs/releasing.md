# Releasing SoundCrate

SoundCrate publishes native GitHub Release archives from the `Release` workflow. The release
artifacts are deliberately built on their native operating systems instead of being cross-compiled:
the Slint/winit desktop stack and audio backends rely on platform-native linkers and system APIs.

## Supported release artifacts

| Platform | Asset |
| --- | --- |
| 64-bit Linux | `soundcrate-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` |
| 64-bit Windows | `soundcrate-vX.Y.Z-x86_64-pc-windows-msvc.zip` |

Each archive has a matching `.sha256` file. Release consumers should verify it before running the
binary.

## Publish a release

1. Update `version` in `Cargo.toml` and refresh `Cargo.lock` if necessary.
2. Run the same local checks enforced by CI:

   ```sh
   cargo fmt --all -- --check
   cargo clippy --all-targets -- -D warnings
   cargo test --all-targets
   cargo build --release --locked
   ```

3. Merge the release change into `main`.
4. Create and push a matching annotated tag:

   ```sh
   git tag -a vX.Y.Z -m "SoundCrate vX.Y.Z"
   git push origin vX.Y.Z
   ```

The `Release` workflow verifies that the tag and Cargo package version agree, builds Linux and
Windows archives, writes SHA-256 checksums, and creates the GitHub Release with generated notes.
It can also be run manually for an existing tag.

## Why not in-app self-update yet?

Distribution is handled through GitHub Release assets with SHA-256 checksums first. A self-updater
would need a stronger trust model (such as signed release manifests) plus platform-specific handling
for replacing a running Windows executable. It is intentionally deferred until installers and
code-signing are available; users can upgrade by downloading a verified release archive today.
