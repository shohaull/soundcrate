# Virtual audio routing via Windows virtual cables and Linux PipeWire

On Linux, SoundCrate creates native virtual audio nodes via PipeWire to expose the **Voice Mix** to communication apps. On Windows, SoundCrate routes the **Voice Mix** to an external user-installed virtual audio cable (such as VB-Cable) rather than implementing and shipping a custom Windows Audio Processing Object (APO) or kernel virtual audio driver.

## Considered Options

- **Custom Windows APO / kernel driver (like Soundpad)**: Seamless zero-setup user experience on Windows, rejected because it requires C++/WDK driver code outside Rust and paid Windows driver/EV code signing certificates that are impractical for an open-source MIT project.
- **External virtual cable on Windows + PipeWire on Linux**: Keeps SoundCrate 100% pure userspace Rust behind a platform audio-routing abstraction, at the cost of requiring Windows users to install a virtual cable for mic-mixing features.
