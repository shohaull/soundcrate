//! SoundCrate: a desktop soundboard built on egui.
//!
//! - [`crate_store`] — the **Crate** domain model and JSON persistence.
//! - [`audio`] — decoding and the **Monitor** output engine.
//! - [`library`] — the **Crate** plus the filesystem operations around it, UI-free.
//! - [`ui`] — the window.

pub mod audio;
pub mod crate_store;
pub mod library;

#[cfg(test)]
mod test_support;

mod ui;

pub use library::Library;
pub use ui::{SoundCrateApp, run_app, run_app_with_crate_path};
