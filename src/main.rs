// Prevent console window in addition to the app window in Windows release builds when, e.g., starting the app via file manager. Ignored on other platforms.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tracing_subscriber::EnvFilter;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // ALSA prints its own diagnostics straight from C on a machine with no usable sound card,
    // which buries real errors. Route them to a null handler; our own tracing covers the rest.
    #[cfg(target_os = "linux")]
    {
        // SAFETY: called once, before any thread is spawned, and snd_lib_error_set_handler
        // accepts a handler that does nothing.
        unsafe {
            alsa_sys_error_silence();
        }
    }

    // Default to warnings only: a machine without a working sound card would otherwise print a
    // wall of ALSA diagnostics on every start. Set RUST_LOG=info (or debug) to see more.
    // winit's X11 backend emits warnings about XSETTINGS/XRandR that no user action can fix.
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("warn,winit=error,x11rb=error")),
        )
        .with_target(false)
        .init();

    soundcrate::run_app()
}

/// Installs a no-op ALSA error handler so its C diagnostics don't reach stderr.
#[cfg(target_os = "linux")]
unsafe fn alsa_sys_error_silence() {
    unsafe extern "C" {
        fn snd_lib_error_set_handler(handler: Option<unsafe extern "C" fn()>) -> i32;
    }
    unsafe extern "C" fn ignore() {}
    // Ignore the result: without libasound this is simply a no-op.
    unsafe {
        let _ = snd_lib_error_set_handler(Some(ignore));
    }
}
