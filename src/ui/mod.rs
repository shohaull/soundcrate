//! The SoundCrate window: immediate-mode layout over the [`Library`] and audio engine.
//!
//! Drawing and acting are separated: the layout functions record what the user asked for in
//! [`Actions`], and [`SoundCrateApp::apply`] mutates the engine and **Crate** afterwards. That
//! keeps every widget closure free of aliasing puzzles and makes the interaction order explicit.

mod theme;
mod widgets;

use crate::audio::decoder::SUPPORTED_EXTENSIONS;
use crate::audio::engine::{AudioEngine, OutputDeviceInfo, PlaybackStatus};
use crate::crate_store::{Id, format_duration_ms};
use crate::library::{Library, duration_label};
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Id as EguiId, Key, Label, Layout, Margin,
    Modifiers, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
    UiBuilder, Vec2, ViewportBuilder,
};
use std::path::PathBuf;
use std::time::Duration;
use tracing::warn;
use widgets::{ButtonKind, Icon, SoundRow};

/// Everything the UI asked for this frame.
#[derive(Default)]
struct Actions {
    add_files: bool,
    dismiss_banner: bool,
    toggle_play_pause: bool,
    stop: bool,
    toggle_mute: bool,
    volume: Option<f32>,
    seek: Option<u64>,
    seeking: Option<bool>,
    set_device: Option<usize>,
    select: Option<Id>,
    play: Option<Id>,
    remove: Option<Id>,
    relocate: Option<Id>,
    rename: Option<Id>,
    clear_search: bool,
}

/// A row as rendered in the list.
struct Row {
    id: Id,
    title: String,
    path: String,
    duration: String,
    missing: bool,
    playing: bool,
    selected: bool,
}

struct Rename {
    id: Id,
    draft: String,
    focus_requested: bool,
}

pub struct SoundCrateApp {
    library: Library,
    engine: AudioEngine,
    devices: Vec<OutputDeviceInfo>,
    device_index: usize,

    search: String,
    selected: Option<Id>,
    muted: bool,
    is_seeking: bool,

    status: PlaybackStatus,
    active_id: Option<Id>,
    position_ms: u64,
    duration_ms: u64,

    banner: Option<(String, bool)>,
    rename: Option<Rename>,
    dropped_hover: bool,
    focused_on_launch: bool,
}

impl SoundCrateApp {
    /// Opens the **Crate** at `crate_path` and its **Monitor** device.
    pub fn new(crate_path: PathBuf) -> Self {
        Self::from_library(Library::open(crate_path))
    }

    fn from_library(library: Library) -> Self {
        let engine = AudioEngine::new(
            library.krate.settings.master_volume,
            library.krate.settings.monitor_device.as_deref(),
        );
        let devices = engine.list_output_devices();
        let device_index = library
            .krate
            .settings
            .monitor_device
            .as_deref()
            .and_then(|name| devices.iter().position(|d| d.name == name))
            .map_or(0, |i| i + 1);

        let mut banner = None;
        if let Some(err) = engine.device_error() {
            warn!(error = %err, "audio output device unavailable");
            banner = Some((format!("Audio output warning: {err}"), true));
        }

        Self {
            library,
            engine,
            devices,
            device_index,
            search: String::new(),
            selected: None,
            muted: false,
            is_seeking: false,
            status: PlaybackStatus::Stopped,
            active_id: None,
            position_ms: 0,
            duration_ms: 0,
            banner,
            rename: None,
            dropped_hover: false,
            focused_on_launch: false,
        }
    }

    // ── State ────────────────────────────────────────────────────────────────

    fn sync(&mut self) {
        let snap = self.engine.snapshot();
        self.status = snap.status;
        self.active_id = snap.active_sound_id.clone();
        self.duration_ms = snap.duration_ms;
        if !self.is_seeking {
            self.position_ms = snap.position_ms;
        }
        if let Some(err) = snap.stream_error {
            self.set_banner(format!("Playback error: {err}"), true);
        }
        self.library.flush_if_due();
    }

    fn set_banner(&mut self, message: impl Into<String>, is_error: bool) {
        let message = message.into();
        self.banner = if message.is_empty() {
            None
        } else {
            Some((message, is_error))
        };
    }

    fn rows(&self) -> Vec<Row> {
        self.library
            .filtered(&self.search)
            .into_iter()
            .map(|sound| {
                let missing = !sound.exists_on_disk();
                Row {
                    id: sound.id.clone(),
                    title: sound.title.clone(),
                    path: sound.path.to_string_lossy().into_owned(),
                    duration: if missing {
                        "missing".to_owned()
                    } else {
                        duration_label(sound.duration_ms)
                    },
                    missing,
                    playing: self.active_id.as_ref() == Some(&sound.id),
                    selected: self.selected.as_ref() == Some(&sound.id),
                }
            })
            .collect()
    }

    // ── Mutations ────────────────────────────────────────────────────────────

    fn play(&mut self, id: &Id) {
        self.selected = Some(id.clone());
        let Some(sound) = self.library.find(id) else {
            return;
        };
        let title = sound.title.clone();
        let path = sound.path.clone();
        if !sound.exists_on_disk() {
            self.set_banner(
                format!("'{title}' is missing on disk. Use Relocate to fix."),
                true,
            );
            return;
        }
        match self.engine.play(id.clone(), &path) {
            Ok(()) => self.set_banner("", false),
            Err(err) => self.set_banner(format!("Could not play '{title}': {err}"), true),
        }
        self.sync();
    }

    fn remove(&mut self, id: &Id) {
        if self.active_id.as_ref() == Some(id) {
            self.engine.stop();
        }
        if let Err(err) = self.library.remove(id) {
            self.set_banner(format!("Could not remove: {err}"), true);
        }
        if self.selected.as_ref() == Some(id) {
            self.selected = None;
        }
    }

    fn set_volume(&mut self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.library.krate.settings.master_volume = volume;
        if volume > 0.0 {
            self.muted = false;
        }
        self.engine
            .set_master_volume(if self.muted { 0.0 } else { volume });
        self.library.touch();
    }

    fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        let volume = self.library.krate.settings.master_volume;
        self.engine
            .set_master_volume(if self.muted { 0.0 } else { volume });
    }

    fn toggle_play_pause(&mut self) {
        self.engine.toggle_pause();
        self.sync();
    }

    fn set_device(&mut self, index: usize) {
        let name = if index == 0 {
            None
        } else {
            self.devices.get(index - 1).map(|d| d.name.clone())
        };
        match self.engine.set_output_device(name.as_deref()) {
            Ok(()) => {
                self.library.krate.settings.monitor_device = name;
                self.device_index = index;
                self.library.touch();
            }
            Err(err) => self.set_banner(format!("Failed to switch audio device: {err}"), true),
        }
    }

    fn add_files(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Add audio files to Crate")
            .add_filter("Audio files", SUPPORTED_EXTENSIONS)
            .pick_files();
        if let Some(files) = picked {
            self.add_paths(&files);
        }
    }

    /// Adds files (and directories) and selects the first one that landed.
    pub fn add_paths(&mut self, paths: &[PathBuf]) {
        let report = self.library.add_paths(paths);
        if let Some(first) = report.first {
            self.selected = Some(first);
        }
        if !report.message.is_empty() {
            self.set_banner(report.message, report.is_error);
        }
    }

    fn relocate(&mut self, id: &Id) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Relocate audio file")
            .add_filter("Audio files", SUPPORTED_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        match self.library.relocate(id, &path) {
            Ok(_) => self.set_banner("", false),
            Err(err) => self.set_banner(format!("Could not relocate: {err}"), true),
        }
    }

    fn apply(&mut self, actions: Actions) {
        if actions.dismiss_banner {
            self.banner = None;
        }
        if actions.clear_search {
            self.search.clear();
        }
        if let Some(volume) = actions.volume {
            self.set_volume(volume);
        }
        if actions.toggle_mute {
            self.toggle_mute();
        }
        if let Some(position) = actions.seek {
            self.position_ms = position;
            self.engine.seek(position);
        }
        if let Some(seeking) = actions.seeking {
            self.is_seeking = seeking;
            if !seeking {
                self.sync();
            }
        }
        if actions.toggle_play_pause {
            self.toggle_play_pause();
        }
        if actions.stop {
            self.engine.stop();
            self.sync();
        }
        if let Some(index) = actions.set_device {
            self.set_device(index);
        }
        if let Some(id) = actions.select {
            self.selected = Some(id);
        }
        if let Some(id) = actions.play {
            self.play(&id);
        }
        if let Some(id) = actions.remove {
            self.remove(&id);
        }
        if let Some(id) = actions.relocate {
            self.relocate(&id);
        }
        if let Some(id) = actions.rename {
            let draft = self
                .library
                .find(&id)
                .map(|s| s.title.clone())
                .unwrap_or_default();
            self.rename = Some(Rename {
                id,
                draft,
                focus_requested: false,
            });
        }
        if actions.add_files {
            self.add_files();
        }
    }

    // ── Input ────────────────────────────────────────────────────────────────

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let (dropped, hovering) = ctx.input(|i| {
            (
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .collect::<Vec<_>>(),
                !i.raw.hovered_files.is_empty(),
            )
        });
        self.dropped_hover = hovering;
        if !dropped.is_empty() {
            self.dropped_hover = false;
            self.add_paths(&dropped);
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context, actions: &mut Actions) {
        if self.rename.is_some() || ctx.memory(|m| m.focused()).is_some() {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
            actions.toggle_play_pause = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            actions.stop = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)) {
            actions.remove = self.selected.clone();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            actions.play = self.selected.clone();
        }
    }

    // ── Layout ───────────────────────────────────────────────────────────────

    fn toolbar(&mut self, ui: &mut Ui, actions: &mut Actions) {
        let rect = Panel::top("toolbar")
            .exact_size(60.0)
            .frame(
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(20, 0)),
            )
            .show(ui, |ui| {
                let full = ui.max_rect();
                let control = Rect::from_min_size(
                    Pos2::new(full.left(), full.center().y - theme::CONTROL_HEIGHT * 0.5),
                    Vec2::new(full.width(), theme::CONTROL_HEIGHT),
                );

                // Place every control on an exact rect. Chained layouts inside a
                // `horizontal` cannot guarantee a shared baseline or a flush right edge.
                let add_width = ui
                    .painter()
                    .layout_no_wrap("Add sounds".to_owned(), theme::body(), Color32::WHITE)
                    .size()
                    .x
                    + 24.0;
                let add_left = control.right() - add_width;
                let device_width = 198.0;
                let device_left = add_left - 8.0 - device_width;
                let search_left = control.left() + 150.0;
                let search_right = device_left - 8.0;

                // Paint the wordmark and count directly: an inline layout would add its
                // own item spacing and push the count underneath the search field.
                let title_font = theme::semibold(theme::TEXT_XL);
                let title_width = ui
                    .painter()
                    .layout_no_wrap(
                        "SoundCrate".to_owned(),
                        title_font.clone(),
                        theme::FOREGROUND,
                    )
                    .size()
                    .x;
                ui.painter().text(
                    Pos2::new(control.left(), control.center().y),
                    Align2::LEFT_CENTER,
                    "SoundCrate",
                    title_font,
                    theme::FOREGROUND,
                );
                let count_x = control.left() + title_width + 10.0;
                ui.painter().text(
                    Pos2::new(count_x, control.center().y),
                    Align2::LEFT_CENTER,
                    self.library.total().to_string(),
                    theme::mono(theme::TEXT_XS),
                    theme::MUTED_FOREGROUND,
                );

                Self::place(
                    ui,
                    Rect::from_min_max(
                        Pos2::new(search_left, control.top()),
                        Pos2::new(search_right, control.bottom()),
                    ),
                    |ui| search_field(ui, &mut self.search, search_right - search_left),
                );

                Self::place(
                    ui,
                    Rect::from_min_max(
                        Pos2::new(device_left, control.top()),
                        Pos2::new(device_left + device_width, control.bottom()),
                    ),
                    |ui| self.device_dropdown(ui, actions),
                );

                Self::place(
                    ui,
                    Rect::from_min_max(
                        Pos2::new(add_left, control.top()),
                        Pos2::new(control.right(), control.bottom()),
                    ),
                    |ui| {
                        if widgets::button(ui, "Add sounds", ButtonKind::Primary, true).clicked() {
                            actions.add_files = true;
                        }
                    },
                );
            })
            .response
            .rect;

        Self::hairline(ui, rect, true);
    }

    fn device_dropdown(&mut self, ui: &mut Ui, actions: &mut Actions) {
        let mut labels = vec!["System Default".to_owned()];
        labels.extend(self.devices.iter().map(|d| {
            if d.is_default {
                format!("{} (default)", d.name)
            } else {
                d.name.clone()
            }
        }));
        let current = labels
            .get(self.device_index)
            .cloned()
            .unwrap_or_else(|| "System Default".to_owned());

        let mut chosen = self.device_index;
        egui::ComboBox::from_id_salt("output-device")
            .width(198.0)
            .truncate()
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (index, label) in labels.iter().enumerate() {
                    ui.selectable_value(&mut chosen, index, label.clone());
                }
            });
        if chosen != self.device_index {
            actions.set_device = Some(chosen);
        }
    }

    fn banner(&mut self, ui: &mut Ui, actions: &mut Actions) {
        let Some((message, is_error)) = self.banner.clone() else {
            return;
        };
        let rect = Panel::top("banner")
            .exact_size(40.0)
            .frame(
                Frame::new()
                    .fill(if is_error { theme::DANGER } else { theme::CARD })
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(20, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    // The button takes the right edge first; a long device error then elides
                    // instead of pushing `Dismiss` out of the window.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::button(ui, "Dismiss", ButtonKind::Default, true).clicked() {
                            actions.dismiss_banner = true;
                        }
                        ui.add_space(8.0);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                Label::new(RichText::new(message).font(theme::body()).color(
                                    if is_error {
                                        theme::DESTRUCTIVE
                                    } else {
                                        theme::MUTED_FOREGROUND
                                    },
                                ))
                                .truncate(),
                            );
                        });
                    });
                });
            })
            .response
            .rect;

        Self::hairline(ui, rect, true);
    }

    fn transport(&mut self, ui: &mut Ui, actions: &mut Actions) {
        let rect = Panel::bottom("transport")
            .exact_size(76.0)
            .frame(
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(20, 0)),
            )
            .show(ui, |ui| {
                let full = ui.max_rect();
                let mid = full.center().y;
                let top = mid - theme::CONTROL_HEIGHT * 0.5;

                // Transport buttons on the left, one 4px gap apart.
                let mut left = full.left();
                let play = Self::place(
                    ui,
                    Rect::from_min_size(Pos2::new(left, top), Vec2::splat(theme::CONTROL_HEIGHT)),
                    |ui| {
                        widgets::icon_button(
                            ui,
                            Icon::Play,
                            self.status == PlaybackStatus::Playing,
                            self.status != PlaybackStatus::Playing,
                            "Play",
                        )
                    },
                );
                if play.clicked() {
                    actions.toggle_play_pause = true;
                }
                left += theme::CONTROL_HEIGHT + 4.0;

                let pause = Self::place(
                    ui,
                    Rect::from_min_size(Pos2::new(left, top), Vec2::splat(theme::CONTROL_HEIGHT)),
                    |ui| {
                        widgets::icon_button(
                            ui,
                            Icon::Pause,
                            self.status == PlaybackStatus::Paused,
                            self.status == PlaybackStatus::Playing,
                            "Pause",
                        )
                    },
                );
                if pause.clicked() {
                    actions.toggle_play_pause = true;
                }
                left += theme::CONTROL_HEIGHT + 4.0;

                let stop = Self::place(
                    ui,
                    Rect::from_min_size(Pos2::new(left, top), Vec2::splat(theme::CONTROL_HEIGHT)),
                    |ui| {
                        widgets::icon_button(
                            ui,
                            Icon::Stop,
                            false,
                            self.status != PlaybackStatus::Stopped,
                            "Stop",
                        )
                    },
                );
                if stop.clicked() {
                    actions.stop = true;
                }

                // Volume group hugs the right margin: mute button, then the slider.
                let volume_width = 110.0;
                let volume_rect = Rect::from_min_size(
                    Pos2::new(full.right() - volume_width, top),
                    Vec2::new(volume_width, theme::CONTROL_HEIGHT),
                );
                let mute_rect = Rect::from_min_size(
                    Pos2::new(volume_rect.left() - 8.0 - theme::CONTROL_HEIGHT, top),
                    Vec2::splat(theme::CONTROL_HEIGHT),
                );

                let (_, state) = Self::place(ui, volume_rect, |ui| {
                    let shown = if self.muted {
                        0.0
                    } else {
                        self.library.krate.settings.master_volume * 100.0
                    };
                    widgets::slider(ui, shown, 0.0..=100.0, volume_width, true)
                });
                if let Some(value) = state.changed {
                    actions.volume = Some(value / 100.0);
                }

                if Self::place(ui, mute_rect, |ui| {
                    widgets::icon_button(
                        ui,
                        if self.muted {
                            Icon::VolumeMute
                        } else {
                            Icon::Volume
                        },
                        self.muted,
                        true,
                        if self.muted { "Unmute" } else { "Mute" },
                    )
                })
                .clicked()
                {
                    actions.toggle_mute = true;
                }

                // Title over the seek bar, filling the room between the buttons and volume.
                let controls_left = full.left() + 3.0 * (theme::CONTROL_HEIGHT + 4.0) + 8.0;
                let controls_right = mute_rect.left() - 16.0;
                let title_height = 18.0;
                // The seek row is only 20px tall visually; its 32px hit area is centred on
                // that row, so the block stays centred as a whole.
                let seek_row_height = 20.0;
                let block_top = mid - (title_height + 2.0 + seek_row_height) * 0.5;

                Self::place(
                    ui,
                    Rect::from_min_size(
                        Pos2::new(controls_left, block_top),
                        Vec2::new(controls_right - controls_left, title_height),
                    ),
                    |ui| {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let title = self
                                .active_id
                                .as_ref()
                                .and_then(|id| self.library.find(id))
                                .map(|s| s.title.clone())
                                .unwrap_or_default();
                            ui.add(
                                Label::new(
                                    RichText::new(if title.is_empty() {
                                        "Nothing playing".to_owned()
                                    } else {
                                        title
                                    })
                                    .font(theme::semibold(theme::TEXT_BASE))
                                    .color(
                                        if self.active_id.is_some() {
                                            theme::FOREGROUND
                                        } else {
                                            theme::MUTED_FOREGROUND
                                        },
                                    ),
                                )
                                .truncate(),
                            );
                        });
                    },
                );

                let seek_center = block_top + title_height + 2.0 + seek_row_height * 0.5;
                let mono = theme::mono(theme::TEXT_XS);
                let position = format_duration_ms(self.position_ms);
                let duration = format_duration_ms(self.duration_ms);
                let painter = ui.painter().clone();
                let position_width = painter
                    .layout_no_wrap(position.clone(), mono.clone(), Color32::WHITE)
                    .size()
                    .x;
                let duration_width = painter
                    .layout_no_wrap(duration.clone(), mono.clone(), Color32::WHITE)
                    .size()
                    .x;
                painter.text(
                    Pos2::new(controls_left, seek_center),
                    Align2::LEFT_CENTER,
                    position,
                    mono.clone(),
                    theme::MUTED_FOREGROUND,
                );
                painter.text(
                    Pos2::new(controls_right, seek_center),
                    Align2::RIGHT_CENTER,
                    duration,
                    mono,
                    theme::MUTED_FOREGROUND,
                );

                let seek_left = controls_left + position_width + 12.0;
                let seek_right = controls_right - duration_width - 12.0;
                let seek_width = (seek_right - seek_left).max(80.0);
                let seek_rect = Rect::from_center_size(
                    Pos2::new((seek_left + seek_right) * 0.5, seek_center),
                    Vec2::new(seek_width, theme::CONTROL_HEIGHT),
                );
                let (_, state) = Self::place(ui, seek_rect, |ui| {
                    let max = (self.duration_ms as f32).max(1.0);
                    widgets::slider(
                        ui,
                        self.position_ms as f32,
                        0.0..=max,
                        seek_width,
                        self.status != PlaybackStatus::Stopped,
                    )
                });
                if let Some(value) = state.changed {
                    actions.seek = Some(value.round() as u64);
                }
                if state.dragging {
                    actions.seeking = Some(true);
                } else if self.is_seeking {
                    actions.seeking = Some(false);
                }
            })
            .response
            .rect;

        Self::hairline(ui, rect, false);
    }

    fn list(&mut self, ui: &mut Ui, actions: &mut Actions) {
        let rows = self.rows();
        let total = self.library.total();
        let selected = self.selected.clone();

        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::BACKGROUND).stroke(Stroke::NONE))
            .show(ui, |ui| {
                if let Some(id) = selected.clone() {
                    Panel::bottom("row-actions")
                        .exact_size(52.0)
                        .frame(
                            Frame::new()
                                .fill(theme::CARD)
                                .stroke(Stroke::new(1.0, theme::BORDER))
                                .inner_margin(Margin::symmetric(20, 0)),
                        )
                        .show(ui, |ui| {
                            ui.horizontal_centered(|ui| {
                                let title = self
                                    .library
                                    .find(&id)
                                    .map(|s| s.title.clone())
                                    .unwrap_or_default();
                                // Buttons take the right edge; the title gets whatever is left and
                                // elides, so a long name can never push them off-screen.
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::button(ui, "Remove", ButtonKind::Danger, true)
                                        .clicked()
                                    {
                                        actions.remove = Some(id.clone());
                                    }
                                    if widgets::button(ui, "Relocate", ButtonKind::Default, true)
                                        .clicked()
                                    {
                                        actions.relocate = Some(id.clone());
                                    }
                                    if widgets::button(ui, "Rename", ButtonKind::Default, true)
                                        .clicked()
                                    {
                                        actions.rename = Some(id.clone());
                                    }
                                    ui.add_space(8.0);
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(
                                            Label::new(
                                                RichText::new(title)
                                                    .font(theme::semibold(theme::TEXT_BASE))
                                                    .color(theme::FOREGROUND),
                                            )
                                            .truncate(),
                                        );
                                    });
                                });
                            });
                        });
                }

                if total == 0 {
                    empty_state(
                        ui,
                        "Your Crate is empty",
                        "Add WAV, MP3, OGG, FLAC, or M4A clips, or drop audio files here.",
                        Some(("Add audio files", ButtonKind::Primary)),
                        actions,
                    );
                } else if rows.is_empty() {
                    empty_state(
                        ui,
                        &format!("No sounds match \"{}\"", self.search),
                        "",
                        Some(("Clear search", ButtonKind::Default)),
                        actions,
                    );
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for row in &rows {
                                let response = widgets::sound_row(
                                    ui,
                                    &SoundRow {
                                        title: &row.title,
                                        path: &row.path,
                                        duration: &row.duration,
                                        missing: row.missing,
                                        playing: row.playing,
                                        selected: row.selected,
                                    },
                                );
                                if response.double_clicked() {
                                    actions.play = Some(row.id.clone());
                                } else if response.clicked() {
                                    actions.select = Some(row.id.clone());
                                }
                            }
                        });
                }
            });
    }

    fn rename_modal(&mut self, ctx: &egui::Context) {
        if self.rename.is_none() {
            return;
        }
        let Some(mut rename) = self.rename.take() else {
            return;
        };

        let mut save = false;
        let mut cancel = false;

        let response = egui::Modal::new(EguiId::unique("rename-sound"))
            .backdrop_color(Color32::from_black_alpha(160))
            .frame(
                Frame::new()
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER_STRONG))
                    .inner_margin(Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    RichText::new("Rename sound")
                        .font(theme::semibold(theme::TEXT_LG))
                        .color(theme::FOREGROUND),
                );
                ui.add_space(12.0);

                let edit = ui.add(
                    TextEdit::singleline(&mut rename.draft)
                        .margin(Margin::symmetric(8, 6))
                        .font(theme::body())
                        .text_color(theme::FOREGROUND)
                        .desired_width(f32::INFINITY),
                );
                if !rename.focus_requested {
                    edit.request_focus();
                    rename.focus_requested = true;
                }
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    save = true;
                }

                ui.add_space(16.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(
                        ui,
                        "Save",
                        ButtonKind::Primary,
                        !rename.draft.trim().is_empty(),
                    )
                    .clicked()
                    {
                        save = true;
                    }
                    if widgets::button(ui, "Cancel", ButtonKind::Default, true).clicked() {
                        cancel = true;
                    }
                });
            });

        if response.should_close() || save {
            cancel = true;
        }
        if save {
            let draft = rename.draft.trim().to_owned();
            if !draft.is_empty()
                && let Err(err) = self.library.rename(&rename.id, &draft)
            {
                self.set_banner(format!("Could not rename: {err}"), true);
            }
        }
        if !cancel {
            self.rename = Some(rename);
        }
    }

    fn drop_overlay(&self, ctx: &egui::Context) {
        if !self.dropped_hover {
            return;
        }
        let screen = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            EguiId::unique("drop-overlay"),
        ));
        painter.rect_filled(
            screen,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(0x19, 0x19, 0x19, 240),
        );
        painter.rect_stroke(
            screen.shrink(1.0),
            CornerRadius::ZERO,
            Stroke::new(1.0, theme::RING),
            StrokeKind::Inside,
        );
        painter.text(
            screen.center(),
            Align2::CENTER_CENTER,
            "Drop audio files to add them",
            theme::semibold(theme::TEXT_LG),
            theme::FOREGROUND,
        );
    }

    /// Runs `add` with its layout constrained to `rect`.
    fn place<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
        ui.scope_builder(UiBuilder::new().max_rect(rect), add).inner
    }

    fn hairline(ui: &Ui, rect: Rect, at_bottom: bool) {
        let y = if at_bottom {
            rect.bottom() - 0.5
        } else {
            rect.top() + 0.5
        };
        ui.painter().line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            Stroke::new(1.0, theme::BORDER),
        );
    }
}

impl SoundCrateApp {
    /// Draws the whole window and applies everything the user asked for this frame.
    ///
    /// Kept separate from [`eframe::App`] so tests can drive the real layout with synthetic
    /// input on a bare [`egui::Context`].
    pub(crate) fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if !self.focused_on_launch {
            self.focused_on_launch = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.sync();
        self.handle_dropped_files(&ctx);

        let mut actions = Actions::default();
        self.handle_keys(&ctx, &mut actions);

        self.transport(ui, &mut actions);
        self.toolbar(ui, &mut actions);
        self.banner(ui, &mut actions);
        self.list(ui, &mut actions);
        self.apply(actions);

        self.rename_modal(&ctx);
        self.drop_overlay(&ctx);

        if self.status == PlaybackStatus::Playing {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
}

impl eframe::App for SoundCrateApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
}

impl Drop for SoundCrateApp {
    fn drop(&mut self) {
        self.library.flush();
    }
}

fn search_field(ui: &mut Ui, text: &mut String, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, theme::CONTROL_HEIGHT), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, CornerRadius::ZERO, theme::FIELD);
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
    widgets::paint_icon(
        &painter,
        Rect::from_center_size(
            Pos2::new(rect.left() + 16.0, rect.center().y),
            Vec2::splat(14.0),
        ),
        Icon::Search,
        theme::MUTED_FOREGROUND,
    );

    let text_rect = Rect::from_min_max(
        Pos2::new(rect.left() + 30.0, rect.top() + 2.0),
        Pos2::new(rect.right() - 8.0, rect.bottom() - 2.0),
    );

    let mut focused = false;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(text_rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            let response = ui.add(
                TextEdit::singleline(text)
                    .frame(Frame::NONE)
                    .margin(Margin::ZERO)
                    .align(Align2::LEFT_CENTER)
                    .hint_text("Search sounds")
                    .font(theme::body())
                    .text_color(theme::FOREGROUND)
                    .desired_width(f32::INFINITY),
            );
            focused = response.has_focus();
        },
    );
    if focused {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::ZERO,
            Stroke::new(1.0, theme::RING),
            StrokeKind::Inside,
        );
    }
}

fn empty_state(
    ui: &mut Ui,
    title: &str,
    description: &str,
    action: Option<(&str, ButtonKind)>,
    actions: &mut Actions,
) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.32);
        ui.label(
            RichText::new(title)
                .font(theme::semibold(theme::TEXT_XL))
                .color(theme::FOREGROUND),
        );
        if !description.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(description)
                    .font(theme::body())
                    .color(theme::MUTED_FOREGROUND),
            );
        }
        if let Some((label, kind)) = action {
            ui.add_space(12.0);
            if widgets::button(ui, label, kind, true).clicked() {
                match label {
                    "Clear search" => actions.clear_search = true,
                    _ => actions.add_files = true,
                }
            }
        }
    });
}

/// Launches SoundCrate using the default **Crate** location.
pub fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    run_with_library(Library::open_default()?)
}

/// Launches SoundCrate backed by the **Crate** at `crate_path`.
pub fn run_app_with_crate_path(crate_path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    run_with_library(Library::open(crate_path))
}

fn run_with_library(library: Library) -> Result<(), Box<dyn std::error::Error>> {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("SoundCrate")
            .with_inner_size([940.0, 620.0])
            .with_min_inner_size([720.0, 480.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "SoundCrate",
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::new(SoundCrateApp::from_library(library)))
        }),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{scratch_dir, write_wav};
    use egui::{Event, Modifiers, PointerButton};
    use std::fs;

    const SCREEN: Vec2 = Vec2::new(940.0, 620.0);

    /// Drives the real window layout with synthetic input, on a bare [`egui::Context`].
    struct Harness {
        ctx: egui::Context,
        app: SoundCrateApp,
        time: f64,
    }

    impl Harness {
        fn new(label: &str, files: &[(&str, u32)]) -> Self {
            let dir = scratch_dir(label);
            let paths: Vec<PathBuf> = files
                .iter()
                .map(|(name, ms)| {
                    let path = dir.join(name);
                    write_wav(&path, *ms);
                    path
                })
                .collect();

            let mut library = Library::open(dir.join("crate.json"));
            library.add_paths(&paths);
            library.flush();

            let mut app = SoundCrateApp::from_library(library);
            // The audio device (or lack of one) is environment-specific and would shift the
            // layout by adding a banner; drop it so every test sees the same window.
            app.banner = None;

            let ctx = egui::Context::default();
            theme::install(&ctx);
            Self {
                ctx,
                app,
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let app = &mut self.app;
            ctx.run_ui(input, |ui| app.draw(ui))
                .drop_without_applying_deltas();
        }

        fn click(&mut self, x: f32, y: f32) {
            let pos = Pos2::new(x, y);
            self.frame(vec![Event::PointerMoved(pos)]);
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }]);
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }]);
        }

        fn key(&mut self, key: Key) {
            let modifiers = Modifiers::NONE;
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            }]);
        }

        fn type_text(&mut self, text: &str) {
            self.frame(vec![Event::Text(text.to_owned())]);
        }

        fn crate_json(&self) -> serde_json::Value {
            let path = &self.app.library.path;
            serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
        }
    }

    #[test]
    fn typing_in_the_search_field_filters_the_list() {
        let mut h = Harness::new(
            "ui-search",
            &[
                ("airhorn.wav", 100),
                ("trombone.wav", 100),
                ("boom.wav", 100),
            ],
        );

        h.click(300.0, 30.0);
        h.type_text("tro");

        assert_eq!(h.app.search, "tro");
        let rows = h.app.rows();
        assert_eq!(rows.len(), 1, "only the trombone should match");
        assert_eq!(rows[0].title, "trombone");
        // Filtering is a view concern: the Crate itself is untouched.
        assert_eq!(h.app.library.total(), 3);
    }

    #[test]
    fn shortcuts_work_after_leaving_the_search_field() {
        let mut h = Harness::new("ui-focus", &[("airhorn.wav", 100), ("trombone.wav", 100)]);

        h.click(300.0, 30.0);
        h.type_text("trombone");
        assert_eq!(h.app.rows().len(), 1);

        // Click the filtered row, then use the Delete shortcut.
        h.click(400.0, 60.0 + 26.0);
        assert_eq!(h.app.rows().len(), 1);
        h.key(Key::Delete);

        assert_eq!(h.app.library.total(), 1);
        assert!(h.app.library.filtered("trombone").is_empty());
    }

    #[test]
    fn clicking_a_row_selects_it_and_delete_removes_it_from_disk() {
        let mut h = Harness::new(
            "ui-delete",
            &[
                ("airhorn.wav", 100),
                ("trombone.wav", 100),
                ("boom.wav", 100),
            ],
        );

        // Second row: 52px rows starting below the 60px toolbar.
        h.click(400.0, 60.0 + theme::ROW_HEIGHT + 26.0);
        let selected = h.app.selected.clone().expect("row was clicked");
        assert_eq!(h.app.library.find(&selected).unwrap().title, "trombone");

        h.key(Key::Delete);
        assert_eq!(h.app.library.total(), 2);
        assert!(h.app.library.find(&selected).is_none());

        let json = h.crate_json();
        assert_eq!(json["sounds"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn rename_modal_saves_the_new_title_to_the_crate() {
        let mut h = Harness::new("ui-rename", &[("airhorn.wav", 100), ("boom.wav", 100)]);

        h.click(400.0, 60.0 + 26.0);
        assert!(h.app.selected.is_some());
        // The action bar is drawn on the frame after the selection.
        h.frame(vec![]);
        h.click(725.0, 518.0);
        assert!(h.app.rename.is_some(), "rename modal should open");

        h.type_text(" (live)");
        h.key(Key::Enter);

        assert!(h.app.rename.is_none(), "Enter should close the modal");
        let json = h.crate_json();
        assert_eq!(json["sounds"][0]["title"], "airhorn (live)");
    }

    #[test]
    fn volume_slider_updates_the_crate_and_the_mute_button_toggles() {
        let mut h = Harness::new("ui-volume", &[("airhorn.wav", 100)]);

        let before = h.app.library.krate.settings.master_volume;
        assert!((before - 0.85).abs() < 0.01, "default volume {before}");

        // The volume slider is the last 110px before the 20px right margin.
        h.click(940.0 - 20.0 - 55.0, 620.0 - 38.0);
        let after = h.app.library.krate.settings.master_volume;
        assert!((after - 0.5).abs() < 0.12, "volume after drag {after}");

        // Muting is view state only, so the stored volume must not change.
        h.click(940.0 - 20.0 - 110.0 - 8.0 - 16.0, 620.0 - 38.0);
        assert!(h.app.muted);
        assert!((h.app.library.krate.settings.master_volume - after).abs() < f32::EPSILON);
    }

    #[test]
    fn a_long_banner_keeps_its_dismiss_button_on_screen() {
        let mut h = Harness::new("ui-banner", &[("airhorn.wav", 100)]);
        h.app.banner = Some((
            "Audio output warning: ALSA lib pcm.c: Unknown PCM default, and then some more text \
             that is long enough to run past the right edge of the window if it is not elided"
                .to_owned(),
            true,
        ));
        h.frame(vec![]);

        // `Dismiss` sits at the right edge of the 40px banner, under the 60px toolbar.
        h.click(880.0, 60.0 + 20.0);
        assert_eq!(h.app.banner, None);
    }

    #[test]
    fn missing_files_keep_their_row_and_play_is_refused_with_a_banner() {
        let mut h = Harness::new("ui-missing", &[("gone.wav", 100)]);

        let path = h.app.library.filtered("").remove(0).path.clone();
        fs::remove_file(&path).unwrap();

        h.frame(vec![]);
        let rows = h.app.rows();
        assert!(rows[0].missing, "row should be marked missing");
        assert_eq!(rows[0].duration, "missing");

        // Double-click the only row: two clicks inside the double-click window.
        h.click(400.0, 60.0 + 26.0);
        h.click(400.0, 60.0 + 26.0);

        let (message, is_error) = h.app.banner.clone().expect("banner should explain");
        assert!(is_error);
        assert!(message.contains("missing"), "banner was {message:?}");
        assert!(message.contains("Relocate"), "banner was {message:?}");
    }
}
