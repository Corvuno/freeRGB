//! Visual identity of the native GUI. Mirrors the design tokens of the former
//! retired Tauri/web desktop app (its `globals.css`) so the native
//! client looks the same: black canvas, neutral surfaces, green accent.

use eframe::egui::{self, Color32, FontFamily, FontId, Rounding, Stroke, TextStyle};

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// `--color-bg`
pub const BG: Color32 = hex(0x000000);
/// `--color-surface`
pub const SURFACE: Color32 = hex(0x212121);
/// `--color-surface-raised`
pub const SURFACE_RAISED: Color32 = hex(0x303030);
/// `--color-surface-sunken`
pub const SURFACE_SUNKEN: Color32 = hex(0x171717);
/// `--color-border` (white at 8 %)
pub const BORDER: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
/// `--color-border-strong` (white at 16 %)
pub const BORDER_STRONG: Color32 = Color32::from_rgba_premultiplied(41, 41, 41, 41);
/// `--color-text`
pub const TEXT: Color32 = hex(0xececec);
/// `--color-text-muted`
pub const TEXT_MUTED: Color32 = hex(0xb4b4b4);
/// `--color-text-subtle`
pub const TEXT_SUBTLE: Color32 = hex(0x8f8f8f);
/// `--color-accent`
pub const ACCENT: Color32 = hex(0x10a37f);
/// Healthy/connected accent.
pub const GOOD: Color32 = ACCENT;
/// `--color-warning`
pub const WARN: Color32 = hex(0xf59e0b);
/// `--color-danger-text`
pub const BAD: Color32 = hex(0xf87171);
/// Translucent accent fill for selected areas.
pub const SELECTION: Color32 = Color32::from_rgba_premultiplied(4, 41, 32, 64);

/// `--radius-control`
pub const RADIUS_CONTROL: f32 = 10.0;
/// `--radius-card`
pub const RADIUS_CARD: f32 = 14.0;

/// Semibold Inter, used for headings and strong text (`font-semibold`).
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Embeds Inter (the web app's `--font-sans`), keeping egui's defaults as
/// fallback for symbols and scripts Inter lacks.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "inter".into(),
        egui::FontData::from_static(include_bytes!("../../freergb-ui/fonts/Inter-Regular.ttf"))
            .into(),
    );
    fonts.font_data.insert(
        "inter-semibold".into(),
        egui::FontData::from_static(include_bytes!("../../freergb-ui/fonts/Inter-SemiBold.ttf"))
            .into(),
    );
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
        list.insert(0, "inter".into());
    }
    let mut bold = vec!["inter-semibold".to_owned()];
    bold.extend(fallback);
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), bold);
    ctx.set_fonts(fonts);
}

/// Focus ring (`--color-info`, the web app's `:focus-visible` outline).
pub const RING: Color32 = hex(0x3b82f6);

/// shadcn/ui `Card`: sunken surface, hairline border, `rounded-card`, `p-5`.
pub fn card() -> egui::Frame {
    egui::Frame::none()
        .fill(SURFACE_SUNKEN)
        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
        .rounding(Rounding::same(RADIUS_CARD))
        .inner_margin(egui::Margin::same(20.0))
        .outer_margin(egui::Margin::symmetric(0.0, 6.0))
}

/// Collapsible card (shadcn `Collapsible` inside a `Card`); drop-in for
/// `ui.collapsing`.
pub fn collapsing<R>(
    ui: &mut egui::Ui,
    title: impl Into<egui::WidgetText>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::CollapsingResponse<R> {
    let title: egui::WidgetText = title.into();
    card()
        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::CollapsingHeader::new(title.strong()).show(ui, |ui| {
                ui.add_space(6.0);
                add(ui)
            })
        })
        .inner
}

/// shadcn `Button` default variant: light fill, dark label.
pub fn primary<'a>(text: impl Into<String>) -> egui::Button<'a> {
    egui::Button::new(
        egui::RichText::new(text.into())
            .color(hex(0x0a0a0a))
            .font(semibold(14.0)),
    )
    .fill(TEXT)
    .stroke(Stroke::NONE)
}

/// shadcn `Button` destructive variant.
pub fn destructive<'a>(text: impl Into<String>) -> egui::Button<'a> {
    egui::Button::new(egui::RichText::new(text.into()).color(Color32::WHITE))
        .fill(hex(0xb91c1c))
        .stroke(Stroke::NONE)
}

/// Installs the shared style on the egui context (call once on startup).
pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = SURFACE_RAISED;
    v.window_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    v.window_rounding = Rounding::same(RADIUS_CONTROL);
    v.menu_rounding = Rounding::same(RADIUS_CONTROL);
    // `--shadow-popover`
    v.popup_shadow = egui::Shadow {
        offset: egui::vec2(0.0, 8.0),
        blur: 24.0,
        spread: 0.0,
        color: Color32::from_black_alpha(128),
    };
    v.window_shadow = v.popup_shadow;
    v.extreme_bg_color = SURFACE_SUNKEN;
    v.faint_bg_color = Color32::from_rgba_premultiplied(8, 8, 8, 8);
    v.code_bg_color = SURFACE_SUNKEN;
    v.hyperlink_color = hex(0x60a5fa);
    v.warn_fg_color = WARN;
    v.error_fg_color = BAD;
    v.override_text_color = None;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;
    v.striped = false;
    v.button_frame = true;
    // Slider fill (`bg-text` range) and text selection share this colour.
    v.selection.bg_fill = Color32::from_rgba_premultiplied(160, 160, 160, 170);
    // Focused text inputs get the blue ring.
    v.selection.stroke = Stroke::new(1.5_f32, RING);
    v.text_cursor.stroke = Stroke::new(1.5_f32, TEXT);
    let radius = Rounding::same(RADIUS_CONTROL);
    let border = Stroke::new(1.0_f32, BORDER_STRONG);
    let w = &mut v.widgets;
    // Labels, separators, card text.
    w.noninteractive.bg_fill = SURFACE;
    w.noninteractive.weak_bg_fill = SURFACE;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    // Outline controls: dark fill + hairline border (buttons, inputs, selects).
    // bg_fill = slider thumbs / checkbox boxes; weak_bg_fill = buttons.
    w.inactive.bg_fill = SURFACE_RAISED;
    w.inactive.weak_bg_fill = SURFACE_SUNKEN;
    w.inactive.bg_stroke = border;
    w.inactive.fg_stroke = Stroke::new(1.5_f32, TEXT);
    w.hovered.bg_fill = hex(0x3a3a3a);
    w.hovered.weak_bg_fill = SURFACE_RAISED;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(61, 61, 61, 61));
    w.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT);
    w.active.bg_fill = Color32::WHITE;
    w.active.weak_bg_fill = hex(0x3a3a3a);
    w.active.bg_stroke = border;
    w.active.fg_stroke = Stroke::new(1.5_f32, TEXT);
    w.open.bg_fill = SURFACE_RAISED;
    w.open.weak_bg_fill = SURFACE_RAISED;
    w.open.bg_stroke = border;
    w.open.fg_stroke = Stroke::new(1.5_f32, TEXT);
    for state in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        state.rounding = radius;
        state.expansion = 0.0;
    }
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;

    let mut style = egui::Style {
        visuals: v,
        ..Default::default()
    };
    // Type scale: caption 12 / small 13 / body 14 / title 16 / section 20 / page 28.
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(12.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(14.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
        (TextStyle::Heading, semibold(20.0)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(8.0, 10.0);
    // `h-9 px-4` buttons and inputs.
    style.spacing.button_padding = egui::vec2(16.0, 8.0);
    style.spacing.interact_size = egui::vec2(40.0, 20.0);
    style.spacing.slider_rail_height = 6.0;
    style.spacing.slider_width = 220.0;
    style.spacing.text_edit_width = 240.0;
    style.spacing.combo_width = 200.0;
    style.spacing.combo_height = 320.0;
    style.spacing.indent = 18.0;
    style.spacing.icon_width = 16.0;
    style.spacing.icon_width_inner = 10.0;
    style.spacing.icon_spacing = 8.0;
    style.spacing.menu_margin = egui::Margin::same(4.0);
    style.spacing.window_margin = egui::Margin::same(16.0);
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.interaction.selectable_labels = false;
    ctx.set_style(style);
}

/// `CardTitle`-sized section heading with breathing room above.
pub fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(title).font(semibold(16.0)).color(TEXT));
}
