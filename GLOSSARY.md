# SoundCrate

A desktop soundboard for organizing audio clips and playing them locally or mixed into a voice communication microphone stream.

## Language

**Sound**:
An entry in a **Crate** uniquely identified by its external audio file path on disk, paired with playback metadata (display title, gain, normalization, and optional hotkey); every **Sound** belongs to at least one **Category**.
_Avoid_: Clip, track, sample, pad

**Category**:
A named, optionally nested grouping of **Sounds** used to organize a **Crate**; a single **Sound** may belong to multiple **Categories**, and deleting a **Category** prunes any **Sound** left without a **Category**.
_Avoid_: Folder, playlist, board, bank

**Crate**:
The persistent collection of **Sounds** and **Categories** managed by SoundCrate.
_Avoid_: Library, soundlist, workspace, pack

**Monitor**:
The local playback output where the user hears triggered **Sounds** without live microphone sidetone.
_Avoid_: Sidetone, preview, local speaker mix

**Voice Mix**:
The combined audio stream sent to voice applications, continuously blending live microphone input with any triggered **Sound**.
_Avoid_: Virtual mic, broadcast mix, mic stream
