use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, RichText,
    Stroke, TextStyle, Ui, Visuals,
};
use ncx_core::ThemeMode;

use crate::icons::{Icon, draw_icon_in_rect, paint_icon};

/// Authentic Antigravity-inspired design tokens:
/// True neutral carbon dark (default) and crisp studio white light mode.
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub bg_canvas: Color32,
    pub bg_sidebar: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_active_row: Color32,
    pub bg_hover: Color32,
    pub bg_user_bubble: Color32,
    pub bg_code: Color32,
    pub border_subtle: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_card_bg: Color32,
    pub accent_card_border: Color32,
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
            ThemeMode::HighContrastDark => Self::high_contrast_dark(),
            ThemeMode::HighContrastLight => Self::high_contrast_light(),
        }
    }

    pub fn high_contrast_dark() -> Self {
        Self {
            is_dark: true,
            bg_canvas: Color32::from_rgb(0, 0, 0),
            bg_sidebar: Color32::from_rgb(10, 10, 12),
            bg_surface: Color32::from_rgb(16, 16, 20),
            bg_elevated: Color32::from_rgb(24, 24, 30),
            bg_active_row: Color32::from_rgb(38, 38, 48),
            bg_hover: Color32::from_rgb(30, 30, 38),
            bg_user_bubble: Color32::from_rgb(20, 20, 26),
            bg_code: Color32::from_rgb(8, 8, 10),
            border_subtle: Color32::from_rgb(120, 120, 134),
            border_strong: Color32::from_rgb(212, 212, 224),
            text_primary: Color32::from_rgb(255, 255, 255),
            text_secondary: Color32::from_rgb(228, 228, 236),
            text_muted: Color32::from_rgb(186, 186, 200),
            accent: Color32::from_rgb(96, 165, 250),
            accent_card_bg: Color32::from_rgb(14, 32, 68),
            accent_card_border: Color32::from_rgb(147, 197, 253),
            success: Color32::from_rgb(74, 222, 128),
            warning: Color32::from_rgb(250, 204, 21),
            danger: Color32::from_rgb(248, 113, 113),
            diff_add_bg: Color32::from_rgba_unmultiplied(34, 197, 94, 42),
            diff_add_fg: Color32::from_rgb(134, 239, 172),
            diff_del_bg: Color32::from_rgba_unmultiplied(239, 68, 68, 42),
            diff_del_fg: Color32::from_rgb(254, 202, 202),
        }
    }

    pub fn high_contrast_light() -> Self {
        Self {
            is_dark: false,
            bg_canvas: Color32::from_rgb(255, 255, 255),
            bg_sidebar: Color32::from_rgb(244, 244, 248),
            bg_surface: Color32::from_rgb(255, 255, 255),
            bg_elevated: Color32::from_rgb(236, 236, 242),
            bg_active_row: Color32::from_rgb(218, 224, 242),
            bg_hover: Color32::from_rgb(228, 232, 240),
            bg_user_bubble: Color32::from_rgb(240, 242, 248),
            bg_code: Color32::from_rgb(244, 244, 248),
            border_subtle: Color32::from_rgb(72, 72, 82),
            border_strong: Color32::from_rgb(18, 18, 22),
            text_primary: Color32::from_rgb(0, 0, 0),
            text_secondary: Color32::from_rgb(24, 24, 28),
            text_muted: Color32::from_rgb(56, 56, 66),
            accent: Color32::from_rgb(29, 78, 216),
            accent_card_bg: Color32::from_rgb(219, 234, 254),
            accent_card_border: Color32::from_rgb(29, 78, 216),
            success: Color32::from_rgb(4, 120, 87),
            warning: Color32::from_rgb(180, 83, 9),
            danger: Color32::from_rgb(185, 28, 28),
            diff_add_bg: Color32::from_rgba_unmultiplied(22, 163, 74, 34),
            diff_add_fg: Color32::from_rgb(20, 83, 45),
            diff_del_bg: Color32::from_rgba_unmultiplied(220, 38, 38, 34),
            diff_del_fg: Color32::from_rgb(127, 29, 29),
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            bg_canvas: Color32::from_rgb(10, 10, 12), // #0A0A0C pure neutral carbon
            bg_sidebar: Color32::from_rgb(17, 17, 20), // #111114 matte charcoal rail
            bg_surface: Color32::from_rgb(20, 20, 24), // #141418 modal / card surface
            bg_elevated: Color32::from_rgb(26, 26, 31), // #1A1A1F composer / controls
            bg_active_row: Color32::from_rgb(35, 35, 41), // #232329 quiet selected row
            bg_hover: Color32::from_rgb(29, 29, 35),  // #1D1D23 subtle hover
            bg_user_bubble: Color32::from_rgb(26, 26, 31), // #1A1A1F calm user card
            bg_code: Color32::from_rgb(15, 15, 18),   // #0F0F12 crisp code surface
            border_subtle: Color32::from_rgb(36, 36, 42), // #24242A hairline
            border_strong: Color32::from_rgb(50, 50, 58), // #32323A crisp divider
            text_primary: Color32::from_rgb(244, 244, 245), // #F4F4F5
            text_secondary: Color32::from_rgb(161, 161, 170), // #A1A1AA
            text_muted: Color32::from_rgb(113, 113, 122), // #71717A
            accent: Color32::from_rgb(79, 125, 243),  // #4F7DF3 Antigravity electric blue
            accent_card_bg: Color32::from_rgb(16, 25, 46), // #10192E selected option card
            accent_card_border: Color32::from_rgb(46, 78, 150), // #2E4E96 subtle blue rim
            success: Color32::from_rgb(52, 211, 153), // #34D399
            warning: Color32::from_rgb(245, 158, 11), // #F59E0B
            danger: Color32::from_rgb(220, 76, 76),   // #DC4C4C Antigravity stop red
            diff_add_bg: Color32::from_rgba_unmultiplied(34, 197, 94, 24),
            diff_add_fg: Color32::from_rgb(110, 231, 183),
            diff_del_bg: Color32::from_rgba_unmultiplied(239, 68, 68, 24),
            diff_del_fg: Color32::from_rgb(252, 165, 165),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            bg_canvas: Color32::from_rgb(255, 255, 255),
            bg_sidebar: Color32::from_rgb(246, 246, 248),
            bg_surface: Color32::from_rgb(255, 255, 255),
            bg_elevated: Color32::from_rgb(242, 242, 245),
            bg_active_row: Color32::from_rgb(232, 232, 237),
            bg_hover: Color32::from_rgb(238, 238, 242),
            bg_user_bubble: Color32::from_rgb(244, 244, 247),
            bg_code: Color32::from_rgb(246, 246, 249),
            border_subtle: Color32::from_rgb(228, 228, 233),
            border_strong: Color32::from_rgb(209, 209, 218),
            text_primary: Color32::from_rgb(17, 17, 20),
            text_secondary: Color32::from_rgb(82, 82, 91),
            text_muted: Color32::from_rgb(113, 113, 122),
            accent: Color32::from_rgb(37, 99, 235),
            accent_card_bg: Color32::from_rgb(239, 244, 255),
            accent_card_border: Color32::from_rgb(59, 130, 246),
            success: Color32::from_rgb(5, 150, 105),
            warning: Color32::from_rgb(217, 119, 6),
            danger: Color32::from_rgb(220, 38, 38),
            diff_add_bg: Color32::from_rgba_unmultiplied(22, 163, 74, 20),
            diff_add_fg: Color32::from_rgb(21, 128, 61),
            diff_del_bg: Color32::from_rgba_unmultiplied(220, 38, 38, 20),
            diff_del_fg: Color32::from_rgb(185, 28, 28),
        }
    }
}

/// Installs crisp native OS UI & monospace fonts (Segoe UI / Consolas on Windows,
/// SF Pro / Menlo on macOS, Inter / DejaVu Sans on Linux) with safe fallback to egui defaults.
pub fn install_native_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let proportional_candidates: &[&str] = &[
        #[cfg(target_os = "windows")]
        r"C:\Windows\Fonts\segoeui.ttf",
        #[cfg(target_os = "macos")]
        "/System/Library/Fonts/SFNS.ttf",
        #[cfg(target_os = "macos")]
        "/System/Library/Fonts/Helvetica.ttc",
        #[cfg(target_os = "linux")]
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        #[cfg(target_os = "linux")]
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        #[cfg(target_os = "linux")]
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ];

    for path in proportional_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "native_ui".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "native_ui".to_owned());
            break;
        }
    }

    let mono_candidates: &[&str] = &[
        #[cfg(target_os = "windows")]
        r"C:\Windows\Fonts\consola.ttf",
        #[cfg(target_os = "macos")]
        "/System/Library/Fonts/Menlo.ttc",
        #[cfg(target_os = "linux")]
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        #[cfg(target_os = "linux")]
        "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
    ];

    for path in mono_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "native_mono".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "native_mono".to_owned());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

pub fn apply_accessibility(ctx: &egui::Context, ui_scale: f32, reduced_motion: bool) {
    ctx.set_zoom_factor(ui_scale.clamp(0.85, 1.50));
    ctx.all_styles_mut(|style| {
        style.animation_time = if reduced_motion { 0.0 } else { 0.0833 };
    });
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
    visuals.selection.bg_fill = p.accent_card_bg;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);

    visuals.widgets.noninteractive.bg_fill = p.bg_surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = p.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = p.bg_active_row;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = p.bg_active_row;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.window_corner_radius = CornerRadius::same(14);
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
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.window_margin = Margin::same(14);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(13.5));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(13.0));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(11.5));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.5));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(18.0));
    });

    p
}

/// Standard comfortable height for primary/secondary action buttons.
pub const BTN_HEIGHT_MD: f32 = 30.0;
/// Compact height for dense inline table/row action buttons (retains full horizontal & vertical padding).
pub const BTN_HEIGHT_SM: f32 = 26.0;

/// Semantic visual styles for uniformly sized, padded Antigravity-inspired buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonTone {
    Primary,
    Secondary,
    Subtle,
    Danger,
    DangerSolid,
    WarningSolid,
    AccentSoft,
}

/// Consistently padded button with uniform height (`min_height`) and optional shared `min_width`
/// so adjacent and stacked buttons align cleanly with zero cramped text.
pub fn styled_button<'a>(
    p: &ThemePalette,
    label: impl Into<String>,
    tone: ButtonTone,
    min_width: f32,
    min_height: f32,
) -> egui::Button<'a> {
    let font_size = if min_height <= BTN_HEIGHT_SM {
        12.0
    } else {
        12.5
    };
    let mut text = RichText::new(label.into()).size(font_size);
    let (fill, stroke) = match tone {
        ButtonTone::Primary => {
            text = text.strong().color(Color32::WHITE);
            (p.accent, Stroke::NONE)
        }
        ButtonTone::Secondary => {
            text = text.color(p.text_primary);
            (p.bg_elevated, Stroke::new(1.0, p.border_subtle))
        }
        ButtonTone::Subtle => {
            text = text.color(p.text_primary);
            (p.bg_active_row, Stroke::new(1.0, p.border_subtle))
        }
        ButtonTone::Danger => {
            text = text.color(p.danger);
            (p.bg_elevated, Stroke::new(1.0, p.border_subtle))
        }
        ButtonTone::DangerSolid => {
            text = text.strong().color(Color32::WHITE);
            (p.danger, Stroke::NONE)
        }
        ButtonTone::WarningSolid => {
            text = text.strong().color(Color32::WHITE);
            (p.warning, Stroke::NONE)
        }
        ButtonTone::AccentSoft => {
            text = text.color(p.accent);
            (p.accent_card_bg, Stroke::new(1.0, p.accent_card_border))
        }
    };

    egui::Button::new(text)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(7))
        .min_size(egui::vec2(min_width, min_height))
}

/// Full-width uniform action button for stacked vertical panels (e.g. Context Inspector).
pub fn full_width_button<'a>(
    ui: &Ui,
    p: &ThemePalette,
    label: impl Into<String>,
    tone: ButtonTone,
) -> egui::Button<'a> {
    styled_button(p, label, tone, ui.available_width(), 32.0)
}

/// Full-width uniform Antigravity card container — always expands cleanly to `available_width`.
pub fn full_width_card<R>(
    ui: &mut Ui,
    p: &ThemePalette,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let w = ui.available_width();
    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width((w - 32.0).max(120.0));
            add_contents(ui)
        })
        .inner
}

/// Antigravity-style selectable card (matching Settings "Knowledge Work" / "Software Engineering").
pub fn selectable_option_card(
    ui: &mut Ui,
    p: &ThemePalette,
    width: f32,
    selected: bool,
    icon: Icon,
    title: &str,
    subtitle: &str,
) -> bool {
    let fill = if selected {
        p.accent_card_bg
    } else {
        p.bg_surface
    };
    let stroke = if selected {
        Stroke::new(1.2, p.accent_card_border)
    } else {
        Stroke::new(1.0, p.border_subtle)
    };

    let resp = Frame::NONE
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                let inner_w = (width - 30.0).max(100.0);
                ui.set_width(inner_w);
                ui.set_min_height(78.0);
                paint_icon(
                    ui,
                    icon,
                    16.0,
                    if selected { p.accent } else { p.text_secondary },
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(title)
                        .size(13.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(3.0);
                ui.label(RichText::new(subtitle).size(11.5).color(p.text_secondary));
            });
        })
        .response;

    let interact = ui.interact(
        resp.rect,
        ui.make_persistent_id(("opt_card", title)),
        egui::Sense::click(),
    );
    interact.clicked()
}

/// Antigravity-style rounded segmented pill toggle (e.g., `Enter | Ctrl+Enter`, `Redact | Strict | Off`).
pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: &ThemePalette,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    Frame::NONE
        .fill(p.bg_code)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            // Shrink-wrap tightly via `ui.horizontal`, reversing iteration if parent layout is RTL
            // so segments ALWAYS appear in natural left-to-right visual order!
            let is_rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.spacing_mut().button_padding = egui::vec2(10.0, 4.0);
                let mut draw_opt = |opt_val: T, label: &str| {
                    let active = *value == opt_val;
                    let btn = egui::Button::new(RichText::new(label).size(12.0).color(if active {
                        p.text_primary
                    } else {
                        p.text_secondary
                    }))
                    .fill(if active {
                        p.bg_active_row
                    } else {
                        Color32::TRANSPARENT
                    })
                    .stroke(if active {
                        Stroke::new(1.0, p.border_strong)
                    } else {
                        Stroke::NONE
                    })
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(0.0, 22.0));
                    if ui.add(btn).clicked() && !active {
                        *value = opt_val;
                        changed = true;
                    }
                };
                if is_rtl {
                    for &(opt_val, label) in options.iter().rev() {
                        draw_opt(opt_val, label);
                    }
                } else {
                    for &(opt_val, label) in options {
                        draw_opt(opt_val, label);
                    }
                }
            });
        });
    changed
}

/// Quiet matte sidebar navigation item with custom vector icon and optional right text/badge.
pub fn sidebar_nav_row(
    ui: &mut Ui,
    p: &ThemePalette,
    icon: Icon,
    label: &str,
    active: bool,
    right_hint: Option<&str>,
) -> bool {
    let width = ui.available_width();
    let height = 30.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());

    if active {
        ui.painter().rect_filled(rect, 7.0, p.bg_active_row);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 7.0, p.bg_hover);
    }

    let fg = if active {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    draw_icon_in_rect(ui.painter(), icon_rect, icon, fg);

    ui.painter().text(
        egui::pos2(rect.left() + 32.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        fg,
    );

    if let Some(hint) = right_hint {
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            hint,
            FontId::proportional(11.5),
            p.text_muted,
        );
    }

    resp.clicked()
}

pub fn pill_badge(ui: &mut Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::NONE
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(fg));
        });
}

pub fn status_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

pub fn hairline_divider(ui: &mut Ui, p: &ThemePalette) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 1.0), egui::Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0, p.border_subtle),
    );
}

pub fn render_diff_block(ui: &mut Ui, p: &ThemePalette, diff: &str) {
    let line_count = diff.lines().take(250).count();
    let natural_h = (line_count as f32 * 18.0 + 10.0).clamp(48.0, 220.0);
    Frame::NONE
        .fill(p.bg_code)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 22.0).max(160.0));
            egui::ScrollArea::both()
                .min_scrolled_height(natural_h)
                .max_height(220.0)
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

/// Compact Antigravity-style relative timestamp (`now`, `12m`, `3h`, `5d`).
pub fn relative_time_short(utc_iso: &str) -> String {
    let Ok(ts) = utc_iso.parse::<jiff::Timestamp>() else {
        return String::new();
    };
    let secs = (jiff::Timestamp::now().as_second() - ts.as_second()).max(0);
    if secs < 60 {
        "now".to_owned()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else if secs < 86_400 * 30 {
        format!("{}d", secs / 86_400)
    } else {
        format!("{}mo", secs / (86_400 * 30))
    }
}
