# SoundCrate

A desktop soundboard for organizing audio clips and playing them locally or mixed into a voice communication microphone stream.

## Language

**Sound**:
An entry in a **Crate** that references an external audio file on disk along with its playback metadata (display title, gain, and optional hotkey).
_Avoid_: Clip, track, sample, pad

**Category**:
A named, optionally nested grouping of **Sounds** used to organize a **Crate**; a single **Sound** may belong to multiple **Categories**.
_Avoid_: Folder, playlist, board, bank

**Crate**:
A collection of **Sounds** and **Categories** managed by SoundCrate.
_Avoid_: Library, soundlist, workspace, pack
