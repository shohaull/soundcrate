//! SoundCrate application library: Crate management, audio playback, and Slint UI wiring.

pub mod audio;
pub mod crate_store;

use crate::audio::decoder::{is_supported_audio_extension, probe_audio_metadata};
use crate::audio::engine::{AudioEngine, PlaybackStatus};
use crate::crate_store::{
    AddSoundOutcome, Crate, SoundId, default_crate_path, format_duration_ms, load_crate, save_crate,
};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use tracing::{error, warn};

slint::include_modules!();

struct AppState {
    crate_path: PathBuf,
    krate: Crate,
    engine: AudioEngine,
    sounds_model: Rc<VecModel<SoundRow>>,
    devices_model: Rc<VecModel<SharedString>>,
    device_names: Vec<Option<String>>,
    selected_sound_id: Option<SoundId>,
    last_active_sound_id: Option<SoundId>,
    search_query: String,
    muted: bool,
    settings_dirty_since: Option<Instant>,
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

        let sounds_model = Rc::new(VecModel::default());
        let devices_model = Rc::new(VecModel::default());

        Self {
            crate_path,
            krate,
            engine,
            sounds_model,
            devices_model,
            device_names: Vec::new(),
            selected_sound_id: None,
            last_active_sound_id: None,
            search_query: String::new(),
            muted: false,
            settings_dirty_since: None,
        }
    }

    fn persist_crate(&mut self, ui: &AppWindow) {
        if let Err(err) = save_crate(&self.crate_path, &self.krate) {
            error!(path = %self.crate_path.display(), error = %err, "failed to save crate");
            set_banner(ui, &format!("Failed to save Crate: {err}"), true);
        }
        self.settings_dirty_since = None;
    }

    fn refresh_devices(&mut self, ui: &AppWindow) {
        let output_devices = self.engine.list_output_devices();
        let mut labels = vec![SharedString::from("System Default")];
        let mut names = vec![None];
        let mut selected_idx: i32 = 0;

        for dev in output_devices {
            let label = if dev.is_default {
                format!("{} (Default)", dev.name)
            } else {
                dev.name.clone()
            };
            if self.krate.settings.monitor_device.as_deref() == Some(dev.name.as_str()) {
                selected_idx = labels.len() as i32;
            }
            labels.push(SharedString::from(label));
            names.push(Some(dev.name));
        }

        self.device_names = names;
        self.devices_model.set_vec(labels);

        let data = ui.global::<AppData>();
        data.set_output_devices(ModelRc::from(self.devices_model.clone()));
        data.set_selected_device_index(selected_idx);
    }

    fn refresh_sounds(&self, ui: &AppWindow) {
        let active_id = self.engine.snapshot().active_sound_id;
        let filtered = self.krate.filter_sounds(&self.search_query, None);

        let rows: Vec<SoundRow> = filtered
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
                playing: active_id.as_ref() == Some(&sound.id),
                selected: self.selected_sound_id.as_ref() == Some(&sound.id),
            })
            .collect();

        self.sounds_model.set_vec(rows);

        let data = ui.global::<AppData>();
        data.set_sounds(ModelRc::from(self.sounds_model.clone()));
        data.set_total_sound_count(self.krate.sounds.len() as i32);
        data.set_selected_sound_id(
            self.selected_sound_id
                .as_ref()
                .map(|id| SharedString::from(id.as_str()))
                .unwrap_or_default(),
        );
    }

    fn add_paths(&mut self, ui: &AppWindow, paths: &[PathBuf]) {
        let expanded = expand_audio_paths(paths);
        if expanded.is_empty() {
            set_banner(ui, "No supported audio files found in selection.", false);
            return;
        }

        let mut added_count = 0usize;
        let mut duplicate_count = 0usize;
        let mut failed_count = 0usize;
        let mut first_id: Option<SoundId> = None;

        for path in expanded {
            let duration_ms = match probe_audio_metadata(&path) {
                Ok(meta) => meta.duration_ms,
                Err(err) => {
                    warn!(path = %path.display(), error = %err, "failed to probe audio file");
                    failed_count += 1;
                    continue;
                }
            };

            match self.krate.add_sound(&path, None, duration_ms, None) {
                Ok(AddSoundOutcome::Added(id)) => {
                    added_count += 1;
                    if first_id.is_none() {
                        first_id = Some(id);
                    }
                }
                Ok(AddSoundOutcome::AlreadyExists(id)) => {
                    duplicate_count += 1;
                    if first_id.is_none() {
                        first_id = Some(id);
                    }
                }
                Err(err) => {
                    warn!(path = %path.display(), error = %err, "failed to add sound");
                    failed_count += 1;
                }
            }
        }

        if let Some(id) = first_id {
            self.selected_sound_id = Some(id);
        }

        if added_count > 0 {
            self.persist_crate(ui);
        }
        self.refresh_sounds(ui);

        if failed_count > 0 {
            set_banner(
                ui,
                &format!(
                    "Added {added_count} sound(s); {failed_count} file(s) could not be decoded."
                ),
                added_count == 0,
            );
        } else if added_count == 0 && duplicate_count > 0 {
            set_banner(
                ui,
                "Selected audio file(s) are already in your Crate.",
                false,
            );
        } else if added_count > 0 {
            clear_banner(ui);
        }
    }

    fn sync_playback(&mut self, ui: &AppWindow) {
        let snap = self.engine.snapshot();
        let data = ui.global::<AppData>();

        let ui_status = match snap.status {
            PlaybackStatus::Stopped => PlaybackUiStatus::Stopped,
            PlaybackStatus::Playing => PlaybackUiStatus::Playing,
            PlaybackStatus::Paused => PlaybackUiStatus::Paused,
        };
        data.set_playback_status(ui_status);

        let title = snap
            .active_sound_id
            .as_ref()
            .and_then(|id| self.krate.find_sound(id))
            .map(|s| SharedString::from(&s.title))
            .unwrap_or_default();
        data.set_active_sound_title(title);

        let pos_ms = snap.position_ms.min(snap.duration_ms.max(snap.position_ms));
        data.set_duration_ms(snap.duration_ms.min(i32::MAX as u64) as i32);
        data.set_duration_text(SharedString::from(format_duration_ms(snap.duration_ms)));
        if !ui.get_is_seeking() {
            let clamped_pos = pos_ms.min(i32::MAX as u64) as i32;
            data.set_position_ms(clamped_pos);
            data.set_seek_position_ms(clamped_pos as f32);
            data.set_position_text(SharedString::from(format_duration_ms(pos_ms)));
        }

        if snap.active_sound_id != self.last_active_sound_id {
            self.last_active_sound_id = snap.active_sound_id;
            self.refresh_sounds(ui);
        }

        if let Some(err) = snap.stream_error {
            set_banner(ui, &format!("Playback error: {err}"), true);
        }

        if let Some(dirty_at) = self.settings_dirty_since
            && dirty_at.elapsed() >= Duration::from_millis(400)
        {
            self.persist_crate(ui);
        }
    }
}

/// Launches the SoundCrate desktop application using the default Crate location.
pub fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    let crate_path = default_crate_path()?;
    run_app_with_crate_path(crate_path)
}

/// Launches the SoundCrate desktop application backed by `crate_path`.
pub fn run_app_with_crate_path(crate_path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let ui = AppWindow::new()?;
    let state = Rc::new(RefCell::new(AppState::new(crate_path)));

    {
        let mut st = state.borrow_mut();
        st.refresh_devices(&ui);
        st.refresh_sounds(&ui);
        let data = ui.global::<AppData>();
        data.set_master_volume(st.krate.settings.master_volume);
        data.set_volume_percent((st.krate.settings.master_volume * 100.0).round());
        data.set_muted(false);
        if let Some(err) = st.engine.device_error() {
            set_banner(&ui, &format!("Audio output warning: {err}"), true);
        }
        st.sync_playback(&ui);
    }

    wire_ui_callbacks(&ui, Rc::clone(&state));
    wire_drag_and_drop(&ui, Rc::clone(&state));

    let timer = Timer::default();
    {
        let ui_weak = ui.as_weak();
        let state_timer = Rc::clone(&state);
        timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
            if let Some(ui) = ui_weak.upgrade() {
                state_timer.borrow_mut().sync_playback(&ui);
            }
        });
    }

    ui.run()?;

    if state.borrow().settings_dirty_since.is_some() {
        let mut st = state.borrow_mut();
        if let Err(err) = save_crate(&st.crate_path, &st.krate) {
            error!(error = %err, "failed to flush crate settings on exit");
        }
        st.settings_dirty_since = None;
    }

    Ok(())
}

fn wire_ui_callbacks(ui: &AppWindow, state: Rc<RefCell<AppState>>) {
    let logic = ui.global::<Logic>();

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_add_sounds_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let picked = rfd::FileDialog::new()
                .set_title("Add Audio Files to Crate")
                .add_filter("Audio Files", crate::audio::decoder::SUPPORTED_EXTENSIONS)
                .pick_files();
            if let Some(files) = picked {
                st.borrow_mut().add_paths(&ui, &files);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_search_changed(move |query| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut st = st.borrow_mut();
            st.search_query = query.to_string();
            st.refresh_sounds(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_select_sound(move |id| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut st = st.borrow_mut();
            st.selected_sound_id = Some(SoundId::new(id.as_str()));
            st.refresh_sounds(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_play_sound(move |id| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let sound_id = SoundId::new(id.as_str());
            let mut st = st.borrow_mut();
            st.selected_sound_id = Some(sound_id.clone());

            let Some(sound) = st.krate.find_sound(&sound_id).cloned() else {
                return;
            };
            if !sound.exists_on_disk() {
                set_banner(
                    &ui,
                    &format!(
                        "'{}' is missing on disk. Click Relocate to fix.",
                        sound.title
                    ),
                    false,
                );
                st.refresh_sounds(&ui);
                return;
            }

            match st.engine.play(sound_id, &sound.path) {
                Ok(()) => {
                    clear_banner(&ui);
                }
                Err(err) => {
                    set_banner(
                        &ui,
                        &format!("Could not play '{}': {err}", sound.title),
                        true,
                    );
                }
            }
            st.sync_playback(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_toggle_play_pause(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut st = st.borrow_mut();
            st.engine.toggle_pause();
            st.sync_playback(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_stop_playback(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut st = st.borrow_mut();
            st.engine.stop();
            st.sync_playback(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_seek_to(move |ms| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut st = st.borrow_mut();
            st.engine.seek(ms.max(0) as u64);
            st.sync_playback(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_volume_changed(move |vol| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let clamped = vol.clamp(0.0, 1.0);
            let mut st = st.borrow_mut();
            st.krate.settings.master_volume = clamped;
            if clamped > 0.0 {
                st.muted = false;
            }
            st.engine
                .set_master_volume(if st.muted { 0.0 } else { clamped });
            st.settings_dirty_since = Some(Instant::now());

            let data = ui.global::<AppData>();
            data.set_master_volume(clamped);
            data.set_muted(st.muted);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_toggle_mute(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut st = st.borrow_mut();
            st.muted = !st.muted;
            let effective = if st.muted {
                0.0
            } else {
                st.krate.settings.master_volume
            };
            st.engine.set_master_volume(effective);

            let data = ui.global::<AppData>();
            data.set_muted(st.muted);
            data.set_master_volume(st.krate.settings.master_volume);
            data.set_volume_percent((effective * 100.0).round());
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_output_device_selected(move |idx| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut st = st.borrow_mut();
            let chosen = st.device_names.get(idx as usize).cloned().flatten();
            match st.engine.set_output_device(chosen.as_deref()) {
                Ok(()) => {
                    st.krate.settings.monitor_device = chosen;
                    st.persist_crate(&ui);
                    clear_banner(&ui);
                }
                Err(err) => {
                    set_banner(&ui, &format!("Failed to switch audio device: {err}"), true);
                    st.refresh_devices(&ui);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_rename_sound(move |id, new_title| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let sound_id = SoundId::new(id.as_str());
            let mut st = st.borrow_mut();
            match st.krate.rename_sound(&sound_id, new_title.as_str()) {
                Ok(()) => {
                    st.persist_crate(&ui);
                    st.refresh_sounds(&ui);
                    st.sync_playback(&ui);
                }
                Err(err) => {
                    set_banner(&ui, &format!("Could not rename sound: {err}"), true);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_relocate_sound(move |id| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let picked = rfd::FileDialog::new()
                .set_title("Relocate Missing Audio File")
                .add_filter("Audio Files", crate::audio::decoder::SUPPORTED_EXTENSIONS)
                .pick_file();
            let Some(new_path) = picked else {
                return;
            };

            let duration_ms = match probe_audio_metadata(&new_path) {
                Ok(meta) => meta.duration_ms,
                Err(err) => {
                    set_banner(&ui, &format!("Invalid audio file: {err}"), true);
                    return;
                }
            };

            let sound_id = SoundId::new(id.as_str());
            let mut st = st.borrow_mut();
            match st.krate.relocate_sound(&sound_id, &new_path, duration_ms) {
                Ok(()) => {
                    st.persist_crate(&ui);
                    st.refresh_sounds(&ui);
                    clear_banner(&ui);
                }
                Err(err) => {
                    set_banner(&ui, &format!("Could not relocate sound: {err}"), true);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        logic.on_remove_sound(move |id| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let sound_id = SoundId::new(id.as_str());
            let mut st = st.borrow_mut();
            if st.engine.snapshot().active_sound_id.as_ref() == Some(&sound_id) {
                st.engine.stop();
            }
            if let Err(err) = st.krate.remove_sound(&sound_id) {
                set_banner(&ui, &format!("Could not remove sound: {err}"), true);
                return;
            }
            if st.selected_sound_id.as_ref() == Some(&sound_id) {
                st.selected_sound_id = None;
            }
            st.persist_crate(&ui);
            st.refresh_sounds(&ui);
            st.sync_playback(&ui);
        });
    }

    {
        let ui_weak = ui.as_weak();
        logic.on_dismiss_banner(move || {
            if let Some(ui) = ui_weak.upgrade() {
                clear_banner(&ui);
            }
        });
    }
}

fn wire_drag_and_drop(ui: &AppWindow, state: Rc<RefCell<AppState>>) {
    let ui_weak = ui.as_weak();
    let dropped_batch: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(Vec::new()));

    ui.window().on_winit_window_event(move |_window, event| {
        match event {
            winit::event::WindowEvent::HoveredFile(_) => {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.global::<AppData>().set_is_drag_hovering(true);
                }
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                dropped_batch.borrow_mut().clear();
                if let Some(ui) = ui_weak.upgrade() {
                    ui.global::<AppData>().set_is_drag_hovering(false);
                }
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                dropped_batch.borrow_mut().push(path.clone());
                if let Some(ui) = ui_weak.upgrade() {
                    ui.global::<AppData>().set_is_drag_hovering(false);
                }
                let batch = std::mem::take(&mut *dropped_batch.borrow_mut());
                if !batch.is_empty()
                    && let Some(ui) = ui_weak.upgrade()
                {
                    state.borrow_mut().add_paths(&ui, &batch);
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

fn expand_audio_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for path in paths {
        collect_audio_files(path, &mut out, 0);
    }
    out
}

fn collect_audio_files(path: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 4 {
        return;
    }
    if path.is_file() {
        if is_supported_audio_extension(path) {
            out.push(path.to_path_buf());
        }
        return;
    }
    if path.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.flatten() {
            collect_audio_files(&entry.path(), out, depth + 1);
        }
    }
}

fn set_banner(ui: &AppWindow, msg: &str, is_error: bool) {
    let data = ui.global::<AppData>();
    data.set_banner_message(SharedString::from(msg));
    data.set_banner_is_error(is_error);
}

fn clear_banner(ui: &AppWindow) {
    let data = ui.global::<AppData>();
    data.set_banner_message(SharedString::default());
    data.set_banner_is_error(false);
}
