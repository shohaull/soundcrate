//! Dark theme ported from `~/repos/website` (shadcn-svelte "vega" preset, neutral base).
//!
//! Every surface and text token is achromatic except `DESTRUCTIVE`, which is reserved for
//! missing files and errors. Corners are square (`--radius: 0`), borders are 1px hairlines,
//! controls are compact (32px). See `docs/design-tokens.md` for the source table.

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle};
use std::collections::BTreeMap;
use std::sync::Arc;

// ── Surfaces ──────────────────────────────────────────────────────────────────
pub const BACKGROUND: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const CARD: Color32 = Color32::from_rgb(0x1b, 0x1b, 0x1b);
pub const MUTED: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
pub const FIELD: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);

// ── Borders ───────────────────────────────────────────────────────────────────
// The site's `--border` is white at 10% over the surface beneath; these are pre-composited
// so the hairline reads the same on every layer.
pub const BORDER: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);

// ── Text ──────────────────────────────────────────────────────────────────────
pub const FOREGROUND: Color32 = Color32::from_rgb(0xfa, 0xfa, 0xfa);
pub const MUTED_FOREGROUND: Color32 = Color32::from_rgb(0xa1, 0xa1, 0xa1);
pub const PRIMARY: Color32 = Color32::from_rgb(0xe5, 0xe5, 0xe5);
pub const PRIMARY_FOREGROUND: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
pub const RING: Color32 = Color32::from_rgb(0x73, 0x73, 0x73);

/// The only hue in the system.
pub const DESTRUCTIVE: Color32 = Color32::from_rgb(0xff, 0x64, 0x67);

// ── Derived control fills ─────────────────────────────────────────────────────
// Pressed/hover shades the site gets from opacity, pre-composited over `CARD`.
pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(0xd4, 0xd4, 0xd4);
pub const PRIMARY_ACTIVE: Color32 = Color32::from_rgb(0xb8, 0xb8, 0xb8);

/// `DESTRUCTIVE` at 12% / 20% / 28% over `BACKGROUND`.
pub const DANGER: Color32 = Color32::from_rgb(0x34, 0x22, 0x22);
pub const DANGER_HOVER: Color32 = Color32::from_rgb(0x47, 0x28, 0x29);
pub const DANGER_ACTIVE: Color32 = Color32::from_rgb(0x59, 0x2e, 0x2f);

pub const SELECTION: Color32 = Color32::from_rgb(0x3f, 0x3f, 0x3f);

// ── Geometry ──────────────────────────────────────────────────────────────────
pub const CONTROL_HEIGHT: f32 = 32.0;
pub const ROW_HEIGHT: f32 = 52.0;

// ── Type ──────────────────────────────────────────────────────────────────────
pub const TEXT_XS: f32 = 11.0;
pub const TEXT_BASE: f32 = 13.0;
pub const TEXT_LG: f32 = 15.0;
pub const TEXT_XL: f32 = 18.0;

const SANS_REGULAR: &str = "Satoshi";
const SANS_SEMIBOLD: &str = "Satoshi Semibold";
const MONO: &str = "Commit Mono";

/// `13px` Satoshi — the body font.
pub fn body() -> FontId {
    FontId::new(TEXT_BASE, FontFamily::Name(Arc::from(SANS_REGULAR)))
}

/// `13px` Satoshi 600 — used for titles and the selected/playing row.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(SANS_SEMIBOLD)))
}

/// `11px` Commit Mono — durations and file paths.
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(MONO)))
}

/// Registers the bundled TTFs and applies the dark palette.
pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    install_style(ctx);
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let mut add = |name: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(
        "satoshi",
        include_bytes!("../../assets/fonts/Satoshi-Regular.ttf"),
    );
    add(
        "satoshi-semibold",
        include_bytes!("../../assets/fonts/Satoshi-Semibold.ttf"),
    );
    add(
        "commit-mono",
        include_bytes!("../../assets/fonts/CommitMono-Regular.ttf"),
    );

    // Keep the built-in fallbacks (emoji, CJK, …) behind the bundled Latin faces.
    let proportional_fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let monospace_fallback = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let mut proportional = vec!["satoshi".to_owned()];
    proportional.extend(proportional_fallback.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Proportional, proportional.clone());

    let mut monospace = vec!["commit-mono".to_owned()];
    monospace.extend(monospace_fallback);
    fonts.families.insert(FontFamily::Monospace, monospace);

    let mut semibold = vec!["satoshi-semibold".to_owned()];
    semibold.extend(proportional);
    fonts
        .families
        .insert(FontFamily::Name(Arc::from(SANS_SEMIBOLD)), semibold);

    // `FontFamily::Name` for the regular face, so call sites can be explicit.
    fonts.families.insert(
        FontFamily::Name(Arc::from(SANS_REGULAR)),
        vec!["satoshi".to_owned()],
    );
    fonts.families.insert(
        FontFamily::Name(Arc::from(MONO)),
        vec!["commit-mono".to_owned()],
    );

    ctx.set_fonts(fonts);
}

fn install_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();

    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = FIELD;
    visuals.text_edit_bg_color = Some(FIELD);
    visuals.faint_bg_color = MUTED;
    visuals.override_text_color = Some(FOREGROUND);
    visuals.hyperlink_color = FOREGROUND;
    visuals.warn_fg_color = DESTRUCTIVE;
    visuals.error_fg_color = DESTRUCTIVE;
    visuals.selection.bg_fill = SELECTION;
    visuals.selection.stroke = Stroke::new(1.0, FOREGROUND);
    visuals.window_corner_radius = 0.into();
    visuals.menu_corner_radius = 0.into();
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.window_stroke = Stroke::new(1.0, BORDER_STRONG);

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = CARD;
    widgets.noninteractive.weak_bg_fill = CARD;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, FOREGROUND);
    widgets.noninteractive.corner_radius = 0.into();

    widgets.inactive.bg_fill = FIELD;
    widgets.inactive.weak_bg_fill = FIELD;
    widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    widgets.inactive.fg_stroke = Stroke::new(1.0, FOREGROUND);
    widgets.inactive.corner_radius = 0.into();

    widgets.hovered.bg_fill = MUTED;
    widgets.hovered.weak_bg_fill = MUTED;
    widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    widgets.hovered.fg_stroke = Stroke::new(1.0, FOREGROUND);
    widgets.hovered.corner_radius = 0.into();

    widgets.active.bg_fill = MUTED;
    widgets.active.weak_bg_fill = MUTED;
    widgets.active.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    widgets.active.fg_stroke = Stroke::new(1.0, FOREGROUND);
    widgets.active.corner_radius = 0.into();

    widgets.open.bg_fill = MUTED;
    widgets.open.weak_bg_fill = MUTED;
    widgets.open.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    widgets.open.fg_stroke = Stroke::new(1.0, FOREGROUND);
    widgets.open.corner_radius = 0.into();

    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        style.override_font_id = Some(body());
        style.text_styles = BTreeMap::from([
            (TextStyle::Small, body()),
            (TextStyle::Body, body()),
            (TextStyle::Button, body()),
            (TextStyle::Monospace, mono(TEXT_XS)),
            (TextStyle::Heading, semibold(TEXT_LG)),
        ]);
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = CONTROL_HEIGHT;
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.floating = false;
    });
}
