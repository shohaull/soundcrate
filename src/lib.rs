//! SoundCrate application library: Crate management, audio playback, and Slint UI wiring.

pub mod audio;
pub mod crate_store;

use crate::audio::decoder::{is_supported_audio_extension, probe_audio_metadata};
use crate::audio::engine::{AudioEngine, PlaybackStatus};
use crate::crate_store::{
    AddSoundOutcome, Crate, Id, default_crate_path, format_duration_ms, load_crate, save_crate,
};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use tracing::{error, warn};

slint::include_modules!();

struct AppState {
    crate_path: PathBuf,
    krate: Crate,
    engine: AudioEngine,
    sounds: Rc<VecModel<SoundRow>>,
    selected: Option<Id>,
    last_active: Option<Id>,
    search: String,
    muted: bool,
    dirty_since: Option<Instant>,
}

impl AppState {
    fn new(crate_path: PathBuf) -> Self {
        let krate = match load_crate(&crate_path) {
            Ok(k) => k,
            Err(err) => {
                error!(path = %crate_path.display(), error = %err, "failed to load crate; starting empty");
                Crate::default()
            }
        };
        let engine = AudioEngine::new(
            krate.settings.master_volume,
            krate.settings.monitor_device.as_deref(),
        );
        Self {
            crate_path,
            krate,
            engine,
            sounds: Rc::new(VecModel::default()),
            selected: None,
            last_active: None,
            search: String::new(),
            muted: false,
            dirty_since: None,
        }
    }

    fn save(&mut self) {
        if let Err(err) = save_crate(&self.crate_path, &self.krate) {
            error!(path = %self.crate_path.display(), error = %err, "failed to save crate");
        }
        self.dirty_since = None;
    }

    fn refresh_devices(&mut self, ui: &AppWindow) {
        let mut labels = vec![SharedString::from("System Default")];
        let mut selected = 0i32;
        for (idx, dev) in self.engine.list_output_devices().into_iter().enumerate() {
            if self.krate.settings.monitor_device.as_deref() == Some(dev.name.as_str()) {
                selected = idx as i32 + 1;
            }
            labels.push(SharedString::from(if dev.is_default {
                format!("{} (default)", dev.name)
            } else {
                dev.name
            }));
        }
        ui.set_output_devices(ModelRc::from(Rc::new(VecModel::from(labels))));
        ui.set_selected_device_index(selected);
    }

    fn refresh_sounds(&self, ui: &AppWindow) {
        let active = self.engine.snapshot().active_sound_id;
        let rows: Vec<SoundRow> = self
            .krate
            .filter_sounds(&self.search, None)
            .into_iter()
            .map(|sound| SoundRow {
                id: SharedString::from(sound.id.as_str()),
                title: SharedString::from(&sound.title),
                duration_text: SharedString::from(
                    sound
                        .duration_ms
                        .map(format_duration_ms)
                        .unwrap_or_else(|| "--:--".to_owned()),
                ),
                path_text: SharedString::from(sound.path.to_string_lossy().as_ref()),
                missing: !sound.exists_on_disk(),
                playing: active.as_ref() == Some(&sound.id),
                selected: self.selected.as_ref() == Some(&sound.id),
            })
            .collect();

        ui.set_total_sound_count(self.krate.sounds.len() as i32);
        ui.set_selected_sound_id(SharedString::from(
            self.selected.as_ref().map_or("", Id::as_str),
        ));
        ui.set_selected_sound_title(SharedString::from(
            self.selected
                .as_ref()
                .and_then(|id| self.krate.find_sound(id))
                .map_or("", |s| s.title.as_str()),
        ));
        self.sounds.set_vec(rows);
        ui.set_sounds(ModelRc::from(self.sounds.clone()));
    }

    fn set_banner(&self, ui: &AppWindow, message: &str, is_error: bool) {
        ui.set_banner_message(SharedString::from(message));
        ui.set_banner_is_error(is_error);
    }

    fn add_paths(&mut self, ui: &AppWindow, paths: &[PathBuf]) {
        let files = expand_audio_paths(paths);
        if files.is_empty() {
            self.set_banner(ui, "No supported audio files found.", false);
            return;
        }

        let (mut added, mut failed, mut first) = (0usize, 0usize, None);
        for path in files {
            let duration = match probe_audio_metadata(&path) {
                Ok(meta) => meta.duration_ms,
                Err(err) => {
                    warn!(path = %path.display(), error = %err, "failed to probe audio file");
                    failed += 1;
                    continue;
                }
            };
            match self.krate.add_sound(&path, duration, None) {
                Ok(AddSoundOutcome::Added(id)) => {
                    added += 1;
                    first.get_or_insert(id);
                }
                Ok(AddSoundOutcome::AlreadyExists(id)) => {
                    first.get_or_insert(id);
                }
                Err(err) => {
                    warn!(path = %path.display(), error = %err, "failed to add sound");
                    failed += 1;
                }
            }
        }

        if added > 0 {
            self.save();
        }
        if let Some(id) = first {
            self.selected = Some(id);
        }
        self.refresh_sounds(ui);

        match (added, failed) {
            (0, 0) => self.set_banner(ui, "Those files are already in your Crate.", false),
            (0, _) => self.set_banner(ui, "None of the selected files could be decoded.", true),
            (_, 0) => self.set_banner(ui, "", false),
            (n, f) => self.set_banner(
                ui,
                &format!("Added {n} sound(s); {f} could not be decoded."),
                false,
            ),
        }
    }

    fn sync_playback(&mut self, ui: &AppWindow) {
        let snap = self.engine.snapshot();
        ui.set_playback_status(match snap.status {
            PlaybackStatus::Stopped => PlaybackUiStatus::Stopped,
            PlaybackStatus::Playing => PlaybackUiStatus::Playing,
            PlaybackStatus::Paused => PlaybackUiStatus::Paused,
        });
        ui.set_active_sound_title(SharedString::from(
            snap.active_sound_id
                .as_ref()
                .and_then(|id| self.krate.find_sound(id))
                .map_or("", |s| s.title.as_str()),
        ));
        ui.set_duration_ms(snap.duration_ms.min(i32::MAX as u64) as f32);
        ui.set_duration_text(SharedString::from(format_duration_ms(snap.duration_ms)));
        if !ui.get_is_seeking() {
            let pos = snap.position_ms;
            ui.set_seek_position_ms(pos as f32);
            ui.set_position_text(SharedString::from(format_duration_ms(pos)));
        }

        if snap.active_sound_id != self.last_active {
            self.last_active = snap.active_sound_id;
            self.refresh_sounds(ui);
        }

        if let Some(err) = snap.stream_error {
            self.set_banner(ui, &format!("Playback error: {err}"), true);
        }

        if self
            .dirty_since
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(400))
        {
            self.save();
        }
    }
}

/// Launches the SoundCrate desktop application using the default Crate location.
pub fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    run_app_with_crate_path(default_crate_path()?)
}

/// Launches the SoundCrate desktop application backed by `crate_path`.
pub fn run_app_with_crate_path(crate_path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let ui = AppWindow::new()?;
    let state = Rc::new(RefCell::new(AppState::new(crate_path)));

    {
        let mut st = state.borrow_mut();
        st.refresh_devices(&ui);
        st.refresh_sounds(&ui);
        let volume = st.krate.settings.master_volume;
        ui.set_master_volume(volume);
        ui.set_volume_percent((volume * 100.0).round());
        ui.set_muted(false);
        if let Some(err) = st.engine.device_error() {
            st.set_banner(&ui, &format!("Audio output warning: {err}"), true);
        }
        st.sync_playback(&ui);
    }

    wire_callbacks(&ui, &state);
    wire_drag_and_drop(&ui, &state);

    let timer = Timer::default();
    {
        let weak = ui.as_weak();
        let st = Rc::clone(&state);
        timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
            if let Some(ui) = weak.upgrade() {
                st.borrow_mut().sync_playback(&ui);
            }
        });
    }

    ui.run()?;

    let mut st = state.borrow_mut();
    if st.dirty_since.is_some() {
        st.save();
    }
    Ok(())
}

/// Wires every window callback.
///
/// Each handler needs the same `weak.upgrade()` + `borrow_mut()` preamble, so `mount` builds the
/// closure once with that boilerplate applied.
fn wire_callbacks(ui: &AppWindow, state: &Rc<RefCell<AppState>>) {
    fn mount(
        ui: &AppWindow,
        state: &Rc<RefCell<AppState>>,
        f: impl Fn(&mut AppState, &AppWindow) + 'static,
    ) -> impl Fn() + 'static {
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move || {
            if let Some(ui) = weak.upgrade() {
                f(&mut st.borrow_mut(), &ui);
            }
        }
    }

    ui.on_add_sounds_clicked({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let picked = rfd::FileDialog::new()
                .set_title("Add audio files to Crate")
                .add_filter("Audio files", crate::audio::decoder::SUPPORTED_EXTENSIONS)
                .pick_files();
            if let Some(files) = picked {
                st.borrow_mut().add_paths(&ui, &files);
            }
        }
    });

    ui.on_dismiss_banner(mount(ui, state, |st, ui| {
        st.set_banner(ui, "", false);
    }));

    ui.on_search_changed({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |query: SharedString| {
            if let Some(ui) = weak.upgrade() {
                let mut st = st.borrow_mut();
                st.search = query.to_string();
                st.refresh_sounds(&ui);
            }
        }
    });

    ui.on_select_sound({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |id: SharedString| {
            if let Some(ui) = weak.upgrade() {
                let mut st = st.borrow_mut();
                st.selected = Some(Id::new(id.as_str()));
                st.refresh_sounds(&ui);
            }
        }
    });

    ui.on_play_sound({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |id: SharedString| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            let sound_id = Id::new(id.as_str());
            st.selected = Some(sound_id.clone());

            let Some(sound) = st.krate.find_sound(&sound_id).cloned() else {
                return;
            };
            if !sound.exists_on_disk() {
                st.set_banner(
                    &ui,
                    &format!("'{}' is missing on disk. Use Relocate to fix.", sound.title),
                    true,
                );
                st.refresh_sounds(&ui);
                return;
            }
            match st.engine.play(sound_id, &sound.path) {
                Ok(()) => st.set_banner(&ui, "", false),
                Err(err) => st.set_banner(
                    &ui,
                    &format!("Could not play '{}': {err}", sound.title),
                    true,
                ),
            }
            st.sync_playback(&ui);
        }
    });

    ui.on_toggle_play_pause(mount(ui, state, |st, ui| {
        st.engine.toggle_pause();
        st.sync_playback(ui);
    }));

    ui.on_stop_playback(mount(ui, state, |st, ui| {
        st.engine.stop();
        st.sync_playback(ui);
    }));

    ui.on_seek_to({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |ms: i32| {
            if let Some(ui) = weak.upgrade() {
                let mut st = st.borrow_mut();
                st.engine.seek(ms.max(0) as u64);
                st.sync_playback(&ui);
            }
        }
    });

    ui.on_volume_changed({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |vol: f32| {
            if let Some(ui) = weak.upgrade() {
                let mut st = st.borrow_mut();
                let clamped = vol.clamp(0.0, 1.0);
                st.krate.settings.master_volume = clamped;
                if clamped > 0.0 {
                    st.muted = false;
                }
                st.engine
                    .set_master_volume(if st.muted { 0.0 } else { clamped });
                st.dirty_since = Some(Instant::now());
                ui.set_master_volume(clamped);
                ui.set_volume_percent((clamped * 100.0).round());
                ui.set_muted(st.muted);
            }
        }
    });

    ui.on_toggle_mute({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move || {
            if let Some(ui) = weak.upgrade() {
                let mut st = st.borrow_mut();
                st.muted = !st.muted;
                let vol = st.krate.settings.master_volume;
                st.engine
                    .set_master_volume(if st.muted { 0.0 } else { vol });
                ui.set_muted(st.muted);
                ui.set_volume_percent((vol * 100.0).round());
            }
        }
    });

    ui.on_output_device_selected({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |index: i32| {
            let Some(ui) = weak.upgrade() else { return };
            let mut st = st.borrow_mut();
            let names = st.engine.list_output_devices();
            // Index 0 is "System Default"; the rest map onto the device list.
            let chosen = usize::try_from(index)
                .ok()
                .filter(|i| *i > 0)
                .and_then(|i| names.get(i - 1))
                .map(|d| d.name.clone());

            match st.engine.set_output_device(chosen.as_deref()) {
                Ok(()) => {
                    st.krate.settings.monitor_device = chosen;
                    st.dirty_since = Some(Instant::now());
                }
                Err(err) => {
                    st.set_banner(&ui, &format!("Failed to switch audio device: {err}"), true)
                }
            }
        }
    });

    ui.on_rename_sound({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |id: SharedString, title: SharedString| {
            if let Some(ui) = weak.upgrade() {
                let mut st = st.borrow_mut();
                if let Err(err) = st.krate.rename_sound(&Id::new(id.as_str()), title.as_str()) {
                    st.set_banner(&ui, &format!("Could not rename: {err}"), true);
                } else {
                    st.save();
                }
                st.refresh_sounds(&ui);
            }
        }
    });

    ui.on_relocate_sound({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |id: SharedString| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(path) = rfd::FileDialog::new()
                .set_title("Relocate audio file")
                .add_filter("Audio files", crate::audio::decoder::SUPPORTED_EXTENSIONS)
                .pick_file()
            else {
                return;
            };

            let mut st = st.borrow_mut();
            match probe_audio_metadata(&path) {
                Ok(meta) => {
                    if let Err(err) =
                        st.krate
                            .relocate_sound(&Id::new(id.as_str()), &path, meta.duration_ms)
                    {
                        st.set_banner(&ui, &format!("Could not relocate: {err}"), true);
                    } else {
                        st.save();
                    }
                }
                Err(err) => st.set_banner(&ui, &format!("Invalid audio file: {err}"), true),
            }
            st.refresh_sounds(&ui);
        }
    });

    ui.on_remove_sound({
        let weak = ui.as_weak();
        let st = Rc::clone(state);
        move |id: SharedString| {
            if let Some(ui) = weak.upgrade() {
                let mut st = st.borrow_mut();
                let sound_id = Id::new(id.as_str());
                if st.engine.snapshot().active_sound_id.as_ref() == Some(&sound_id) {
                    st.engine.stop();
                }
                if st.krate.remove_sound(&sound_id).is_ok() {
                    st.selected = None;
                    st.save();
                }
                st.refresh_sounds(&ui);
            }
        }
    });
}

/// Accepts OS drag-and-drop of audio files onto the window.
///
/// winit reports one event per dragged file, so files are batched until `DroppedFile` completes
/// the set (or the hover is cancelled).
fn wire_drag_and_drop(ui: &AppWindow, state: &Rc<RefCell<AppState>>) {
    let weak = ui.as_weak();
    let st = Rc::clone(state);
    let batch: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(Vec::new()));

    ui.window().on_winit_window_event(move |_window, event| {
        match event {
            winit::event::WindowEvent::HoveredFile(path) => {
                if is_supported_audio_extension(path)
                    && let Some(ui) = weak.upgrade()
                {
                    ui.set_is_drag_hovering(true);
                }
                batch.borrow_mut().push(path.clone());
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                batch.borrow_mut().clear();
                if let Some(ui) = weak.upgrade() {
                    ui.set_is_drag_hovering(false);
                }
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                batch.borrow_mut().push(path.clone());
                if let Some(ui) = weak.upgrade() {
                    ui.set_is_drag_hovering(false);
                    let files = std::mem::take(&mut *batch.borrow_mut());
                    if !files.is_empty() {
                        st.borrow_mut().add_paths(&ui, &files);
                    }
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Expands directories into the audio files they contain (one level of nesting deep).
fn expand_audio_paths(paths: &[impl AsRef<Path>]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in paths {
        let path = path.as_ref();
        if path.is_dir() {
            collect_audio_files(path, &mut out, 0);
        } else if is_supported_audio_extension(path) {
            out.push(path.to_path_buf());
        }
    }
    out
}

fn collect_audio_files(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_audio_files(&path, out, depth + 1);
        } else if is_supported_audio_extension(&path) {
            out.push(path);
        }
    }
}
