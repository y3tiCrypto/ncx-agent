use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, RichText, Stroke, TextStyle, Ui, Visuals,
};
use ncx_core::ThemeMode;

/// Antigravity-inspired design tokens for Dark (Default) and Light themes.
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_user_bubble: Color32,
    pub bg_code: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub diff_add_bg: Color32,
    pub diff_add_fg: Color32,
    pub diff_del_bg: Color32,
    pub diff_del_fg: Color32,
}

impl ThemePalette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            bg_canvas: Color32::from_rgb(13, 16, 23),
            bg_sidebar: Color32::from_rgb(18, 22, 32),
            bg_surface: Color32::from_rgb(23, 28, 40),
            bg_elevated: Color32::from_rgb(30, 37, 52),
            bg_user_bubble: Color32::from_rgb(28, 40, 68),
            bg_code: Color32::from_rgb(15, 19, 28),
            border_subtle: Color32::from_rgb(38, 46, 64),
            border_strong: Color32::from_rgb(56, 68, 92),
            text_primary: Color32::from_rgb(237, 241, 247),
            text_secondary: Color32::from_rgb(158, 170, 192),
            text_muted: Color32::from_rgb(108, 118, 138),
            accent: Color32::from_rgb(99, 132, 255),
            accent_soft: Color32::from_rgb(28, 42, 76),
            success: Color32::from_rgb(52, 211, 153),
            warning: Color32::from_rgb(251, 191, 36),
            danger: Color32::from_rgb(248, 113, 113),
            diff_add_bg: Color32::from_rgba_unmultiplied(34, 197, 94, 28),
            diff_add_fg: Color32::from_rgb(110, 231, 183),
            diff_del_bg: Color32::from_rgba_unmultiplied(239, 68, 68, 28),
            diff_del_fg: Color32::from_rgb(252, 165, 165),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            bg_canvas: Color32::from_rgb(247, 248, 251),
            bg_sidebar: Color32::from_rgb(239, 242, 247),
            bg_surface: Color32::from_rgb(255, 255, 255),
            bg_elevated: Color32::from_rgb(242, 245, 250),
            bg_user_bubble: Color32::from_rgb(232, 238, 255),
            bg_code: Color32::from_rgb(241, 244, 249),
            border_subtle: Color32::from_rgb(220, 226, 236),
            border_strong: Color32::from_rgb(194, 204, 222),
            text_primary: Color32::from_rgb(20, 25, 35),
            text_secondary: Color32::from_rgb(76, 88, 108),
            text_muted: Color32::from_rgb(120, 132, 154),
            accent: Color32::from_rgb(59, 99, 246),
            accent_soft: Color32::from_rgb(226, 234, 255),
            success: Color32::from_rgb(5, 150, 105),
            warning: Color32::from_rgb(217, 119, 6),
            danger: Color32::from_rgb(220, 38, 38),
            diff_add_bg: Color32::from_rgba_unmultiplied(22, 163, 74, 22),
            diff_add_fg: Color32::from_rgb(21, 128, 61),
            diff_del_bg: Color32::from_rgba_unmultiplied(220, 38, 38, 22),
            diff_del_fg: Color32::from_rgb(185, 28, 28),
        }
    }
}

pub fn apply_theme(ctx: &egui::Context, mode: ThemeMode) -> ThemePalette {
    let p = ThemePalette::for_mode(mode);
    let mut visuals = if p.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.bg_surface;
    visuals.extreme_bg_color = p.bg_code;
    visuals.faint_bg_color = p.bg_elevated;
    visuals.override_text_color = Some(p.text_primary);
    visuals.hyperlink_color = p.accent;
    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);

    visuals.widgets.noninteractive.bg_fill = p.bg_surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = p.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = p.accent_soft;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = p.accent;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::new(1.0, p.border_strong);

    let egui_theme = if p.is_dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(egui_theme);
    ctx.style_mut_of(egui_theme, |style| {
        style.visuals = visuals;
        style.url_in_tooltip = true;
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.window_margin = Margin::same(12);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(13.5));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.0));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.0));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(18.0));
    });

    p
}

pub fn card_frame(p: &ThemePalette) -> Frame {
    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
}

pub fn elevated_card_frame(p: &ThemePalette) -> Frame {
    Frame::NONE
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
}

pub fn pill_badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(fg));
        });
}

pub fn status_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

pub fn render_diff_block(ui: &mut Ui, p: &ThemePalette, diff: &str) {
    Frame::NONE
        .fill(p.bg_code)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            egui::ScrollArea::both()
                .max_height(240.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for line in diff.lines().take(250) {
                        let (bg, fg) = if line.starts_with('+') && !line.starts_with("+++") {
                            (Some(p.diff_add_bg), p.diff_add_fg)
                        } else if line.starts_with('-') && !line.starts_with("---") {
                            (Some(p.diff_del_bg), p.diff_del_fg)
                        } else if line.starts_with("@@") {
                            (None, p.accent)
                        } else {
                            (None, p.text_secondary)
                        };
                        let mut text = RichText::new(line).monospace().size(12.0).color(fg);
                        if let Some(bg_col) = bg {
                            text = text.background_color(bg_col);
                        }
                        ui.label(text);
                    }
                });
        });
}

pub fn format_tokens_short(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn format_ctx_short(ctx: u32) -> String {
    if ctx >= 1_000_000 {
        format!("{}M ctx", ctx / 1_000_000)
    } else if ctx >= 1_000 {
        format!("{}K ctx", ctx / 1_000)
    } else {
        format!("{ctx} ctx")
    }
}
