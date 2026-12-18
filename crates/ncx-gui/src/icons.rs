use egui::{Color32, Pos2, Rect, Stroke, Ui, Vec2, pos2};

/// Crisp minimalist vector icons painted directly via `egui::Painter`.
/// Zero dependency on Unicode glyph coverage or icon fonts — razor-sharp at any DPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Plus,
    ChevronDown,
    ArrowUp,
    StopSquare,
    Sidebar,
    Search,
    Folder,
    Gear,
    Sparkle,
    Plug,
    Layers,
    Chart,
    Shield,
    Sun,
    Moon,
    PanelRight,
    Pin,
    Trash,
    Close,
    Refresh,
    Cloud,
    Server,
    Code,
    Sliders,
    Info,
    Copy,
    Check,
    Edit,
    Undo,
    Bookmark,
    Bolt,
    Mic,
    MicOff,
    Volume,
    Waveform,
    Monitor,
    Play,
}

/// Allocates a `size x size` rect and paints the requested geometric icon centered inside.
pub fn paint_icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    draw_icon_in_rect(ui.painter(), rect, icon, color);
}

pub fn draw_icon_in_rect(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let stroke = Stroke::new((s * 0.19).clamp(1.2, 2.0), color);
    let thin = Stroke::new((s * 0.15).clamp(1.1, 1.6), color);

    match icon {
        Icon::Plus => {
            let r = s * 0.62;
            painter.line_segment([pos2(c.x - r, c.y), pos2(c.x + r, c.y)], stroke);
            painter.line_segment([pos2(c.x, c.y - r), pos2(c.x, c.y + r)], stroke);
        }
        Icon::ChevronDown => {
            let w = s * 0.52;
            let h = s * 0.28;
            painter.line_segment([pos2(c.x - w, c.y - h), pos2(c.x, c.y + h)], stroke);
            painter.line_segment([pos2(c.x, c.y + h), pos2(c.x + w, c.y - h)], stroke);
        }
        Icon::ArrowUp => {
            let h = s * 0.58;
            let w = s * 0.45;
            painter.line_segment([pos2(c.x, c.y + h), pos2(c.x, c.y - h)], stroke);
            painter.line_segment([pos2(c.x - w, c.y - h * 0.15), pos2(c.x, c.y - h)], stroke);
            painter.line_segment([pos2(c.x + w, c.y - h * 0.15), pos2(c.x, c.y - h)], stroke);
        }
        Icon::StopSquare => {
            let r = s * 0.48;
            painter.rect_filled(Rect::from_center_size(c, Vec2::splat(r * 2.0)), 2.0, color);
        }
        Icon::Sidebar => {
            let box_r = Rect::from_center_size(c, Vec2::new(s * 1.45, s * 1.25));
            painter.rect_stroke(box_r, 2.5, thin, egui::StrokeKind::Middle);
            let split_x = box_r.left() + box_r.width() * 0.34;
            painter.line_segment(
                [pos2(split_x, box_r.top()), pos2(split_x, box_r.bottom())],
                thin,
            );
        }
        Icon::PanelRight => {
            let box_r = Rect::from_center_size(c, Vec2::new(s * 1.45, s * 1.25));
            painter.rect_stroke(box_r, 2.5, thin, egui::StrokeKind::Middle);
            let split_x = box_r.right() - box_r.width() * 0.34;
            painter.line_segment(
                [pos2(split_x, box_r.top()), pos2(split_x, box_r.bottom())],
                thin,
            );
        }
        Icon::Search => {
            let r = s * 0.44;
            let center = pos2(c.x - s * 0.12, c.y - s * 0.12);
            painter.circle_stroke(center, r, stroke);
            let dir = Vec2::splat(0.707);
            painter.line_segment(
                [center + dir * r, pos2(c.x + s * 0.65, c.y + s * 0.65)],
                stroke,
            );
        }
        Icon::Folder => {
            let l = c.x - s * 0.72;
            let r = c.x + s * 0.72;
            let t = c.y - s * 0.52;
            let b = c.y + s * 0.56;
            let tab_r = c.x - s * 0.08;
            let tab_b = t + s * 0.24;
            let pts = [
                pos2(l, b),
                pos2(l, t),
                pos2(tab_r - s * 0.12, t),
                pos2(tab_r, tab_b),
                pos2(r, tab_b),
                pos2(r, b),
                pos2(l, b),
            ];
            for win in pts.windows(2) {
                painter.line_segment([win[0], win[1]], thin);
            }
        }
        Icon::Gear => {
            painter.circle_stroke(c, s * 0.28, thin);
            painter.circle_stroke(c, s * 0.58, thin);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let dx = ang.cos();
                let dy = ang.sin();
                painter.line_segment(
                    [
                        pos2(c.x + dx * s * 0.56, c.y + dy * s * 0.56),
                        pos2(c.x + dx * s * 0.78, c.y + dy * s * 0.78),
                    ],
                    thin,
                );
                painter.line_segment(
                    [
                        pos2(c.x - dx * s * 0.56, c.y - dy * s * 0.56),
                        pos2(c.x - dx * s * 0.78, c.y - dy * s * 0.78),
                    ],
                    thin,
                );
            }
        }
        Icon::Sparkle => {
            // 4-point Antigravity/Gemini star glyph
            let outer = s * 0.72;
            let inner = s * 0.20;
            let pts = [
                pos2(c.x, c.y - outer),
                pos2(c.x + inner, c.y - inner),
                pos2(c.x + outer, c.y),
                pos2(c.x + inner, c.y + inner),
                pos2(c.x, c.y + outer),
                pos2(c.x - inner, c.y + inner),
                pos2(c.x - outer, c.y),
                pos2(c.x - inner, c.y - inner),
            ];
            painter.add(egui::Shape::convex_polygon(
                pts.to_vec(),
                color,
                Stroke::NONE,
            ));
        }
        Icon::Plug => {
            let box_r =
                Rect::from_center_size(pos2(c.x, c.y + s * 0.05), Vec2::new(s * 0.9, s * 0.65));
            painter.rect_stroke(box_r, 2.5, thin, egui::StrokeKind::Middle);
            painter.line_segment(
                [
                    pos2(c.x - s * 0.24, box_r.top()),
                    pos2(c.x - s * 0.24, c.y - s * 0.65),
                ],
                thin,
            );
            painter.line_segment(
                [
                    pos2(c.x + s * 0.24, box_r.top()),
                    pos2(c.x + s * 0.24, c.y - s * 0.65),
                ],
                thin,
            );
            painter.line_segment([pos2(c.x, box_r.bottom()), pos2(c.x, c.y + s * 0.72)], thin);
        }
        Icon::Layers => {
            // Stacked diamond layers (Skills / Plugins)
            let w = s * 0.68;
            let h = s * 0.28;
            let top = pos2(c.x, c.y - s * 0.28);
            let pts = [
                pos2(top.x, top.y - h),
                pos2(top.x + w, top.y),
                pos2(top.x, top.y + h),
                pos2(top.x - w, top.y),
                pos2(top.x, top.y - h),
            ];
            for win in pts.windows(2) {
                painter.line_segment([win[0], win[1]], thin);
            }
            let mid_y = c.y + s * 0.14;
            painter.line_segment([pos2(c.x - w, mid_y), pos2(c.x, mid_y + h)], thin);
            painter.line_segment([pos2(c.x, mid_y + h), pos2(c.x + w, mid_y)], thin);
            let bot_y = c.y + s * 0.44;
            painter.line_segment([pos2(c.x - w, bot_y), pos2(c.x, bot_y + h)], thin);
            painter.line_segment([pos2(c.x, bot_y + h), pos2(c.x + w, bot_y)], thin);
        }
        Icon::Chart => {
            let b = c.y + s * 0.6;
            painter.line_segment([pos2(c.x - s * 0.65, b), pos2(c.x + s * 0.65, b)], thin);
            painter.line_segment(
                [
                    pos2(c.x - s * 0.42, b),
                    pos2(c.x - s * 0.42, c.y + s * 0.05),
                ],
                stroke,
            );
            painter.line_segment([pos2(c.x, b), pos2(c.x, c.y - s * 0.48)], stroke);
            painter.line_segment(
                [
                    pos2(c.x + s * 0.42, b),
                    pos2(c.x + s * 0.42, c.y - s * 0.18),
                ],
                stroke,
            );
        }
        Icon::Shield => {
            let pts = [
                pos2(c.x, c.y - s * 0.72),
                pos2(c.x + s * 0.58, c.y - s * 0.45),
                pos2(c.x + s * 0.52, c.y + s * 0.12),
                pos2(c.x, c.y + s * 0.72),
                pos2(c.x - s * 0.52, c.y + s * 0.12),
                pos2(c.x - s * 0.58, c.y - s * 0.45),
                pos2(c.x, c.y - s * 0.72),
            ];
            for win in pts.windows(2) {
                painter.line_segment([win[0], win[1]], thin);
            }
        }
        Icon::Sun => {
            painter.circle_stroke(c, s * 0.34, thin);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (dx, dy) = (ang.cos(), ang.sin());
                painter.line_segment(
                    [
                        pos2(c.x + dx * s * 0.52, c.y + dy * s * 0.52),
                        pos2(c.x + dx * s * 0.76, c.y + dy * s * 0.76),
                    ],
                    thin,
                );
            }
        }
        Icon::Moon => {
            // Crisp crescent moon: outer C-arc + inner concave arc joining the two tips
            let r = s * 0.60;
            let mut pts = Vec::with_capacity(20);
            for step in 0..=10 {
                let t = 0.55 + (step as f32 / 10.0) * 4.55;
                pts.push(pos2(c.x + t.cos() * r, c.y + t.sin() * r));
            }
            let tip_a = pts[0];
            let tip_b = *pts.last().unwrap_or(&c);
            let inner_c = pos2(c.x + s * 0.34, c.y - s * 0.24);
            let inner_r = s * 0.52;
            let a0 = (tip_b.y - inner_c.y).atan2(tip_b.x - inner_c.x);
            let a1 = (tip_a.y - inner_c.y).atan2(tip_a.x - inner_c.x);
            let mut sweep = a1 - a0;
            if sweep < 0.0 {
                sweep += std::f32::consts::TAU;
            }
            if sweep > std::f32::consts::PI {
                sweep -= std::f32::consts::TAU;
            }
            for step in 1..=8 {
                let t = a0 + (step as f32 / 8.0) * sweep;
                pts.push(pos2(
                    inner_c.x + t.cos() * inner_r,
                    inner_c.y + t.sin() * inner_r,
                ));
            }
            for win in pts.windows(2) {
                painter.line_segment([win[0], win[1]], thin);
            }
        }
        Icon::Pin => {
            painter.circle_stroke(pos2(c.x, c.y - s * 0.25), s * 0.32, thin);
            painter.line_segment([pos2(c.x, c.y + s * 0.08), pos2(c.x, c.y + s * 0.68)], thin);
        }
        Icon::Trash => {
            let top = c.y - s * 0.38;
            painter.line_segment([pos2(c.x - s * 0.55, top), pos2(c.x + s * 0.55, top)], thin);
            painter.line_segment(
                [
                    pos2(c.x - s * 0.22, top - s * 0.2),
                    pos2(c.x + s * 0.22, top - s * 0.2),
                ],
                thin,
            );
            let body = Rect::from_min_max(
                pos2(c.x - s * 0.42, top),
                pos2(c.x + s * 0.42, c.y + s * 0.62),
            );
            painter.rect_stroke(body, 1.5, thin, egui::StrokeKind::Middle);
        }
        Icon::Close => {
            let r = s * 0.46;
            painter.line_segment([pos2(c.x - r, c.y - r), pos2(c.x + r, c.y + r)], stroke);
            painter.line_segment([pos2(c.x + r, c.y - r), pos2(c.x - r, c.y + r)], stroke);
        }
        Icon::Refresh => {
            let r = s * 0.52;
            let mut prev: Option<Pos2> = None;
            for step in 0..=10 {
                let t = -0.4 + (step as f32 / 10.0) * 4.7;
                let pt = pos2(c.x + t.cos() * r, c.y + t.sin() * r);
                if let Some(p0) = prev {
                    painter.line_segment([p0, pt], thin);
                }
                prev = Some(pt);
            }
            let tip = pos2(c.x + r * 0.92, c.y - r * 0.38);
            painter.line_segment([tip, pos2(tip.x - s * 0.32, tip.y - s * 0.06)], thin);
            painter.line_segment([tip, pos2(tip.x - s * 0.04, tip.y - s * 0.32)], thin);
        }
        Icon::Cloud => {
            let b = c.y + s * 0.36;
            painter.line_segment([pos2(c.x - s * 0.55, b), pos2(c.x + s * 0.55, b)], thin);
            painter.circle_stroke(pos2(c.x - s * 0.38, c.y + s * 0.12), s * 0.24, thin);
            painter.circle_stroke(pos2(c.x + s * 0.02, c.y - s * 0.08), s * 0.36, thin);
            painter.circle_stroke(pos2(c.x + s * 0.42, c.y + s * 0.14), s * 0.22, thin);
        }
        Icon::Server => {
            let r1 =
                Rect::from_center_size(pos2(c.x, c.y - s * 0.30), Vec2::new(s * 1.35, s * 0.48));
            let r2 =
                Rect::from_center_size(pos2(c.x, c.y + s * 0.32), Vec2::new(s * 1.35, s * 0.48));
            painter.rect_stroke(r1, 2.0, thin, egui::StrokeKind::Middle);
            painter.rect_stroke(r2, 2.0, thin, egui::StrokeKind::Middle);
            painter.circle_filled(pos2(r1.left() + s * 0.25, r1.center().y), 1.5, color);
            painter.circle_filled(pos2(r2.left() + s * 0.25, r2.center().y), 1.5, color);
        }
        Icon::Code => {
            let w = s * 0.62;
            let h = s * 0.42;
            painter.line_segment([pos2(c.x - w * 0.45, c.y - h), pos2(c.x - w, c.y)], thin);
            painter.line_segment([pos2(c.x - w, c.y), pos2(c.x - w * 0.45, c.y + h)], thin);
            painter.line_segment([pos2(c.x + w * 0.45, c.y - h), pos2(c.x + w, c.y)], thin);
            painter.line_segment([pos2(c.x + w, c.y), pos2(c.x + w * 0.45, c.y + h)], thin);
        }
        Icon::Sliders => {
            for (dy, knob_x) in [(-0.42, -0.20), (0.0, 0.26), (0.42, -0.10)] {
                let y = c.y + s * dy;
                painter.line_segment([pos2(c.x - s * 0.65, y), pos2(c.x + s * 0.65, y)], thin);
                painter.circle_filled(pos2(c.x + s * knob_x, y), s * 0.18, color);
            }
        }
        Icon::Info => {
            painter.circle_stroke(c, s * 0.66, thin);
            painter.circle_filled(pos2(c.x, c.y - s * 0.26), s * 0.11, color);
            painter.line_segment(
                [pos2(c.x, c.y - s * 0.04), pos2(c.x, c.y + s * 0.36)],
                stroke,
            );
        }
        Icon::Copy => {
            let back = Rect::from_center_size(
                pos2(c.x + s * 0.14, c.y - s * 0.14),
                Vec2::new(s * 0.92, s * 1.05),
            );
            let front = Rect::from_center_size(
                pos2(c.x - s * 0.14, c.y + s * 0.14),
                Vec2::new(s * 0.92, s * 1.05),
            );
            painter.rect_stroke(back, 2.0, thin, egui::StrokeKind::Middle);
            painter.rect_stroke(front, 2.0, thin, egui::StrokeKind::Middle);
        }
        Icon::Check => {
            painter.line_segment(
                [
                    pos2(c.x - s * 0.56, c.y + s * 0.02),
                    pos2(c.x - s * 0.12, c.y + s * 0.48),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(c.x - s * 0.12, c.y + s * 0.48),
                    pos2(c.x + s * 0.62, c.y - s * 0.44),
                ],
                stroke,
            );
        }
        Icon::Edit => {
            painter.line_segment(
                [
                    pos2(c.x - s * 0.52, c.y + s * 0.52),
                    pos2(c.x + s * 0.42, c.y - s * 0.42),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(c.x + s * 0.16, c.y - s * 0.58),
                    pos2(c.x + s * 0.58, c.y - s * 0.16),
                ],
                thin,
            );
            painter.line_segment(
                [
                    pos2(c.x - s * 0.62, c.y + s * 0.62),
                    pos2(c.x - s * 0.25, c.y + s * 0.52),
                ],
                thin,
            );
        }
        Icon::Undo => {
            let r = s * 0.48;
            let arc_c = pos2(c.x + s * 0.06, c.y + s * 0.12);
            let mut prev: Option<Pos2> = None;
            for step in 0..=8 {
                let t = -std::f32::consts::FRAC_PI_2 + (step as f32 / 8.0) * std::f32::consts::PI;
                let pt = pos2(arc_c.x + t.cos() * r, arc_c.y + t.sin() * r);
                if let Some(p0) = prev {
                    painter.line_segment([p0, pt], thin);
                }
                prev = Some(pt);
            }
            let tip = pos2(c.x - s * 0.58, c.y - s * 0.36);
            painter.line_segment([tip, pos2(arc_c.x, c.y - s * 0.36)], thin);
            painter.line_segment([tip, pos2(tip.x + s * 0.30, tip.y - s * 0.24)], thin);
            painter.line_segment([tip, pos2(tip.x + s * 0.30, tip.y + s * 0.24)], thin);
        }
        Icon::Bookmark => {
            let l = c.x - s * 0.44;
            let r = c.x + s * 0.44;
            let t = c.y - s * 0.62;
            let b = c.y + s * 0.62;
            let notch = c.y + s * 0.28;
            painter.line_segment([pos2(l, t), pos2(r, t)], thin);
            painter.line_segment([pos2(l, t), pos2(l, b)], thin);
            painter.line_segment([pos2(r, t), pos2(r, b)], thin);
            painter.line_segment([pos2(l, b), pos2(c.x, notch)], thin);
            painter.line_segment([pos2(r, b), pos2(c.x, notch)], thin);
        }
        Icon::Bolt => {
            let pts = [
                pos2(c.x + s * 0.14, c.y - s * 0.72),
                pos2(c.x - s * 0.48, c.y + s * 0.06),
                pos2(c.x - s * 0.02, c.y + s * 0.06),
                pos2(c.x - s * 0.16, c.y + s * 0.72),
                pos2(c.x + s * 0.48, c.y - s * 0.08),
                pos2(c.x + s * 0.02, c.y - s * 0.08),
            ];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], thin);
            }
            painter.line_segment([pts[pts.len() - 1], pts[0]], thin);
        }
        Icon::Mic | Icon::MicOff => {
            // Capsule body
            let cap_r =
                Rect::from_center_size(pos2(c.x, c.y - s * 0.18), Vec2::new(s * 0.56, s * 0.90));
            painter.rect_stroke(cap_r, s * 0.28, thin, egui::StrokeKind::Middle);
            // U-shaped cradle arc under capsule
            let cradle_r = s * 0.54;
            let cradle_c = pos2(c.x, c.y - s * 0.02);
            let mut prev: Option<Pos2> = None;
            for step in 0..=8 {
                let t = (step as f32 / 8.0) * std::f32::consts::PI;
                let pt = pos2(
                    cradle_c.x + t.cos() * cradle_r,
                    cradle_c.y + t.sin() * cradle_r,
                );
                if let Some(p0) = prev {
                    painter.line_segment([p0, pt], thin);
                }
                prev = Some(pt);
            }
            // Stand stem + base
            painter.line_segment(
                [pos2(c.x, cradle_c.y + cradle_r), pos2(c.x, c.y + s * 0.74)],
                thin,
            );
            painter.line_segment(
                [
                    pos2(c.x - s * 0.34, c.y + s * 0.74),
                    pos2(c.x + s * 0.34, c.y + s * 0.74),
                ],
                thin,
            );
            if matches!(icon, Icon::MicOff) {
                painter.line_segment(
                    [
                        pos2(c.x - s * 0.66, c.y - s * 0.62),
                        pos2(c.x + s * 0.66, c.y + s * 0.62),
                    ],
                    stroke,
                );
            }
        }
        Icon::Volume => {
            // Speaker cone + 2 crisp sound arcs
            let pts = [
                pos2(c.x - s * 0.66, c.y - s * 0.24),
                pos2(c.x - s * 0.32, c.y - s * 0.24),
                pos2(c.x + s * 0.06, c.y - s * 0.56),
                pos2(c.x + s * 0.06, c.y + s * 0.56),
                pos2(c.x - s * 0.32, c.y + s * 0.24),
                pos2(c.x - s * 0.66, c.y + s * 0.24),
                pos2(c.x - s * 0.66, c.y - s * 0.24),
            ];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], thin);
            }
            for radius in [s * 0.36, s * 0.62] {
                let mut prev: Option<Pos2> = None;
                for step in 0..=6 {
                    let t = -0.68 + (step as f32 / 6.0) * 1.36;
                    let pt = pos2(c.x + s * 0.14 + t.cos() * radius, c.y + t.sin() * radius);
                    if let Some(p0) = prev {
                        painter.line_segment([p0, pt], thin);
                    }
                    prev = Some(pt);
                }
            }
        }
        Icon::Waveform => {
            // 5-bar Jarvis / voice equalizer waveform
            let bars: [(f32, f32); 5] = [
                (-0.62, 0.28),
                (-0.31, 0.56),
                (0.0, 0.76),
                (0.31, 0.48),
                (0.62, 0.26),
            ];
            for (x_off, half_h) in bars {
                let x = c.x + s * x_off;
                painter.line_segment(
                    [pos2(x, c.y - s * half_h), pos2(x, c.y + s * half_h)],
                    stroke,
                );
            }
        }
        Icon::Monitor => {
            // Crisp desktop monitor bezel + stand stem + base
            let screen =
                Rect::from_center_size(pos2(c.x, c.y - s * 0.14), Vec2::new(s * 1.48, s * 1.02));
            painter.rect_stroke(screen, 2.2, thin, egui::StrokeKind::Middle);
            painter.line_segment(
                [pos2(c.x, screen.bottom()), pos2(c.x, c.y + s * 0.68)],
                thin,
            );
            painter.line_segment(
                [
                    pos2(c.x - s * 0.42, c.y + s * 0.68),
                    pos2(c.x + s * 0.42, c.y + s * 0.68),
                ],
                thin,
            );
        }
        Icon::Play => {
            // Crisp outline play triangle
            let pts = [
                pos2(c.x - s * 0.42, c.y - s * 0.56),
                pos2(c.x + s * 0.58, c.y),
                pos2(c.x - s * 0.42, c.y + s * 0.56),
                pos2(c.x - s * 0.42, c.y - s * 0.56),
            ];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], stroke);
            }
        }
    }
}

/// Clean icon-only hoverable toolbar button (Antigravity chrome style).
pub fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    size: f32,
    color: Color32,
    hover_bg: Color32,
    tooltip: &str,
) -> egui::Response {
    let dim = Vec2::splat(size + 12.0);
    let (rect, resp) = ui.allocate_exact_size(dim, egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 7.0, hover_bg);
    }
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(size));
    draw_icon_in_rect(ui.painter(), icon_rect, icon, color);
    resp.on_hover_text(tooltip)
}
