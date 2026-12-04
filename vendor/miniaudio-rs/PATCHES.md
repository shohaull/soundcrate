# SoundCrate compatibility patch

This directory is a source snapshot of
[`andreasOM/miniaudio-rs`](https://github.com/andreasOM/miniaudio-rs) at
`f515086b16ff0afed5d31e0f0428850953ac7433`, licensed under MIT.

`om-fork-miniaudio` 0.12.2 compiles against its Linux pre-generated bindings but fails on Windows:
recent bindgen output represents C bitfields as getter methods, while the safe wrapper accesses the
same names as fields. SoundCrate carries the small compatibility patch until the upstream crate
publishes a fixed release. The affected safe-wrapper accesses now call the generated getters in:

- `miniaudio/src/channel_conv.rs`
- `miniaudio/src/device_io.rs`
- `miniaudio/src/ring_buffers.rs`

The dependency stays on pre-generated bindings, preserving the project’s no-libclang WSL build.
