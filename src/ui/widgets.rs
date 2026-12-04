//! Hand-drawn controls.
//!
//! egui's stock widgets are themed globally in [`crate::ui::theme`], but the pieces that carry
//! the site's look — the 32px square buttons, the hairline seek track, the compact sound rows —
//! are drawn here so their geometry matches the design rather than egui's defaults.

use crate::ui::theme;
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind,
    Ui, Vec2,
    text::{LayoutJob, TextWrapping},
};
use std::ops::RangeInclusive;

// ── Icons ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Stop,
    Volume,
    VolumeMute,
    Search,
}

/// Paints `icon` centred in `rect`, using `rect`'s shorter side as the icon box.
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let box_rect = Rect::from_center_size(rect.center(), Vec2::splat(side));
    let p = |x: f32, y: f32| {
        Pos2::new(
            box_rect.left() + x * box_rect.width(),
            box_rect.top() + y * box_rect.height(),
        )
    };
    let stroke = Stroke::new((side * 0.09).max(1.0), color);

    match icon {
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![p(0.30, 0.15), p(0.30, 0.85), p(0.82, 0.50)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            for x in [0.30, 0.58] {
                painter.rect_filled(
                    Rect::from_min_max(p(x, 0.16), p(x + 0.14, 0.84)),
                    CornerRadius::ZERO,
                    color,
                );
            }
        }
        Icon::Stop => {
            painter.rect_filled(
                Rect::from_min_max(p(0.24, 0.24), p(0.76, 0.76)),
                CornerRadius::ZERO,
                color,
            );
        }
        Icon::Volume | Icon::VolumeMute => {
            painter.add(Shape::convex_polygon(
                vec![
                    p(0.10, 0.38),
                    p(0.28, 0.38),
                    p(0.50, 0.14),
                    p(0.50, 0.86),
                    p(0.28, 0.62),
                    p(0.10, 0.62),
                ],
                color,
                Stroke::NONE,
            ));
            if icon == Icon::Volume {
                for radius in [0.20, 0.32] {
                    painter.add(Shape::line(
                        arc(p(0.52, 0.5), radius * box_rect.width(), -55.0, 55.0),
                        Stroke::new(stroke.width * 0.8, color),
                    ));
                }
            } else {
                painter.line_segment([p(0.62, 0.30), p(0.92, 0.70)], stroke);
                painter.line_segment([p(0.92, 0.30), p(0.62, 0.70)], stroke);
            }
        }
        Icon::Search => {
            painter.circle_stroke(p(0.42, 0.42), box_rect.width() * 0.26, stroke);
            painter.line_segment([p(0.62, 0.62), p(0.88, 0.88)], stroke);
        }
    }
}

fn arc(center: Pos2, radius: f32, start_deg: f32, end_deg: f32) -> Vec<Pos2> {
    let steps = 12;
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let degrees = start_deg + (end_deg - start_deg) * t;
            let radians = degrees.to_radians();
            Pos2::new(
                center.x + radius * radians.cos(),
                center.y + radius * radians.sin(),
            )
        })
        .collect()
}

// ── Buttons ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// Hairline outline over the surface.
    Default,
    /// Near-white fill, dark text — the primary action.
    Primary,
    /// Destructive tint, red text.
    Danger,
}

/// A 32px-tall button sized to its label.
pub fn button(ui: &mut Ui, label: &str, kind: ButtonKind, enabled: bool) -> Response {
    let font = theme::body();
    let text_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x;
    let size = Vec2::new(text_width + 24.0, theme::CONTROL_HEIGHT);

    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if !ui.is_rect_visible(rect) {
        return response;
    }

    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();

    let (fill, border, text_color) = match kind {
        ButtonKind::Primary if enabled => (
            if pressed {
                theme::PRIMARY_ACTIVE
            } else if hovered {
                theme::PRIMARY_HOVER
            } else {
                theme::PRIMARY
            },
            Color32::TRANSPARENT,
            theme::PRIMARY_FOREGROUND,
        ),
        ButtonKind::Danger if enabled => (
            if pressed {
                theme::DANGER_ACTIVE
            } else if hovered {
                theme::DANGER_HOVER
            } else {
                theme::DANGER
            },
            theme::BORDER,
            theme::DESTRUCTIVE,
        ),
        _ if !enabled => (Color32::TRANSPARENT, theme::BORDER, theme::MUTED_FOREGROUND),
        _ => (
            if pressed {
                theme::MUTED
            } else if hovered {
                theme::FIELD
            } else {
                Color32::TRANSPARENT
            },
            if hovered {
                theme::BORDER_STRONG
            } else {
                theme::BORDER
            },
            theme::FOREGROUND,
        ),
    };

    let painter = ui.painter();
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::ZERO, fill);
    }
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        text_color,
    );

    response
}

/// A square 32×32 icon button.
pub fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    active: bool,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(theme::CONTROL_HEIGHT), sense);

    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let pressed = enabled && response.is_pointer_button_down_on();
        let fill = if pressed {
            theme::MUTED
        } else if hovered {
            theme::FIELD
        } else {
            Color32::TRANSPARENT
        };
        let painter = ui.painter();
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::ZERO, fill);
        }
        let color = if !enabled {
            theme::MUTED_FOREGROUND.gamma_multiply(0.5)
        } else if active {
            theme::FOREGROUND
        } else {
            theme::MUTED_FOREGROUND
        };
        paint_icon(painter, rect.shrink(8.0), icon, color);
    }

    if !tooltip.is_empty() {
        response.clone().on_hover_text(tooltip)
    } else {
        response
    }
}

// ── Seek / volume slider ──────────────────────────────────────────────────────

pub struct SliderState {
    /// The user is currently dragging the knob; playback position must not overwrite it.
    pub dragging: bool,
    /// New value, when it changed this frame.
    pub changed: Option<f32>,
}

/// A 3px hairline track with an 8px square knob.
pub fn slider(
    ui: &mut Ui,
    value: f32,
    range: RangeInclusive<f32>,
    width: f32,
    enabled: bool,
) -> (Response, SliderState) {
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, theme::CONTROL_HEIGHT), sense);

    let (min, max) = (*range.start(), *range.end());
    let span = (max - min).max(f32::EPSILON);
    let mut ratio = ((value - min) / span).clamp(0.0, 1.0);

    let mut state = SliderState {
        dragging: false,
        changed: None,
    };

    if enabled {
        let pointer_down = ui.input(|i| i.pointer.primary_down());
        let engaged = response.is_pointer_button_down_on() && pointer_down;
        if engaged {
            state.dragging = true;
            if let Some(pos) = response.interact_pointer_pos() {
                let knob = 8.0;
                let track_left = rect.left() + knob / 2.0;
                let track_width = (rect.width() - knob).max(1.0);
                let r = ((pos.x - track_left) / track_width).clamp(0.0, 1.0);
                ratio = r;
                state.changed = Some(min + r * span);
            }
        }
    }

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let track_y = rect.center().y;
        let track_left = rect.left() + 4.0;
        let track_right = rect.right() - 4.0;
        let track_width = (track_right - track_left).max(1.0);
        let fill_color = if enabled {
            theme::FOREGROUND
        } else {
            theme::MUTED_FOREGROUND.gamma_multiply(0.5)
        };

        painter.line_segment(
            [
                Pos2::new(track_left, track_y),
                Pos2::new(track_right, track_y),
            ],
            Stroke::new(3.0, theme::BORDER),
        );
        let filled_to = track_left + track_width * ratio;
        if filled_to > track_left {
            painter.line_segment(
                [
                    Pos2::new(track_left, track_y),
                    Pos2::new(filled_to, track_y),
                ],
                Stroke::new(3.0, fill_color),
            );
        }
        painter.rect_filled(
            Rect::from_center_size(Pos2::new(filled_to, track_y), Vec2::splat(8.0)),
            CornerRadius::ZERO,
            fill_color,
        );
    }

    (response, state)
}

// ── Sound row ─────────────────────────────────────────────────────────────────

pub struct SoundRow<'a> {
    pub title: &'a str,
    pub path: &'a str,
    pub duration: &'a str,
    pub missing: bool,
    pub playing: bool,
    pub selected: bool,
}

/// A 52px list row: title over the file path, duration right-aligned.
pub fn sound_row(ui: &mut Ui, row: &SoundRow<'_>) -> Response {
    let width = ui.available_width();
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, theme::ROW_HEIGHT), Sense::click());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter().clone();
        let background = if row.selected {
            theme::MUTED
        } else if response.hovered() {
            theme::FIELD
        } else {
            Color32::TRANSPARENT
        };
        if background != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::ZERO, background);
        }

        if row.playing {
            painter.rect_filled(
                Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
                CornerRadius::ZERO,
                theme::FOREGROUND,
            );
        }

        let left = rect.left() + 20.0;
        let right = rect.right() - 20.0;

        let duration_font = theme::mono(theme::TEXT_XS);
        let duration_color = if row.missing {
            theme::DESTRUCTIVE
        } else {
            theme::MUTED_FOREGROUND
        };
        let duration_width = painter
            .layout_no_wrap(
                row.duration.to_owned(),
                theme::mono(theme::TEXT_XS),
                Color32::WHITE,
            )
            .size()
            .x;
        let title_width = (right - left - duration_width - 16.0).max(24.0);

        let title_font = if row.playing {
            theme::semibold(theme::TEXT_BASE)
        } else {
            theme::body()
        };
        let title_color = if row.missing {
            theme::DESTRUCTIVE
        } else {
            theme::FOREGROUND
        };
        let title_galley = elided(ui, row.title, title_font, title_color, title_width);
        let path_galley = elided(
            ui,
            row.path,
            theme::mono(theme::TEXT_XS),
            theme::MUTED_FOREGROUND,
            right - left,
        );

        // Center the two text boxes as a block, with a 2px gap like the design.
        let title_height = title_galley.size().y;
        let block_height = title_height + 2.0 + path_galley.size().y;
        // Galley boxes include leading, which sits heavier below the ink; lift the block
        // slightly so the two lines look centred rather than sitting low.
        let block_top = rect.center().y - block_height * 0.5 - 3.0;
        // Duration shares the title's line, so the right column aligns with the first
        // line instead of floating between the title and the path.
        painter.text(
            Pos2::new(right, block_top + 4.0),
            Align2::RIGHT_TOP,
            row.duration,
            duration_font,
            duration_color,
        );
        painter.galley(Pos2::new(left, block_top), title_galley, title_color);
        painter.galley(
            Pos2::new(left, block_top + title_height + 2.0),
            path_galley,
            theme::MUTED_FOREGROUND,
        );

        if !row.selected {
            painter.line_segment(
                [
                    Pos2::new(rect.left(), rect.bottom() - 0.5),
                    Pos2::new(rect.right(), rect.bottom() - 0.5),
                ],
                Stroke::new(1.0, theme::BORDER),
            );
        }
    }

    response
}

/// Lays out a single line of text, truncating with `…` at `max_width`.
fn elided(
    ui: &mut Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple(text.to_owned(), font, color, max_width);
    job.wrap = TextWrapping {
        max_width,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.fonts_mut(|f| f.layout_job(job))
}
