//! The launcher's look: a racing look of the port's own, not the game's menus (their pictures,
//! colours and motifs are the game's makers'). Graphite with a faint diagonal weave, slanted
//! tabs and buttons, amber for what is chosen, a chequered strip under the title. All of it is
//! drawn here: no picture, font or motif of the game goes into the launcher.

use launcher::Look;
use launcher::egui::text::{LayoutJob, TextFormat};
use launcher::egui::{
    self, Color32, CornerRadius, FontId, Frame, Galley, Margin, Painter, Pos2, Rect, Response,
    RichText, Sense, Shape, Stroke, TextStyle, Ui, Vec2, pos2, vec2,
};
use std::sync::Arc;

const GRAPHITE_TOP: Color32 = Color32::from_rgb(40, 43, 50);
const GRAPHITE_BOTTOM: Color32 = Color32::from_rgb(16, 17, 21);
const GRAPHITE: Color32 = Color32::from_rgb(28, 30, 36);
/// text on amber
const INK: Color32 = Color32::from_rgb(20, 18, 14);
const TEXT: Color32 = Color32::from_rgb(222, 226, 234);
const TEXT_DIM: Color32 = Color32::from_rgb(140, 146, 158);
const AMBER: Color32 = Color32::from_rgb(255, 178, 30);
const AMBER_HOT: Color32 = Color32::from_rgb(255, 204, 90);

/// How far the slanted boxes lean (points across their height).
const LEAN: f32 = 9.0;

pub struct MotorheadLook;

impl Look for MotorheadLook {
    fn window_size(&self) -> ([f32; 2], [f32; 2]) {
        ([800.0, 600.0], [660.0, 500.0])
    }

    fn install(&self, ctx: &egui::Context) {
        let mut style = (*ctx.global_style()).clone();
        style.visuals = egui::Visuals::dark();
        let v = &mut style.visuals;
        v.panel_fill = GRAPHITE_BOTTOM;
        v.window_fill = GRAPHITE;
        v.window_stroke = Stroke::new(1.0, TEXT_DIM);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.extreme_bg_color = Color32::from_rgb(12, 13, 16);
        v.faint_bg_color = GRAPHITE;
        v.hyperlink_color = AMBER_HOT;
        v.error_fg_color = self.error_colour();
        v.selection.bg_fill = AMBER;
        v.selection.stroke = Stroke::new(1.0, INK);
        let w = &mut v.widgets;
        for (wv, fill, stroke, text) in [
            (&mut w.noninteractive, GRAPHITE, alpha(TEXT_DIM, 110), TEXT),
            (
                &mut w.inactive,
                Color32::from_rgb(44, 47, 56),
                TEXT_DIM,
                TEXT,
            ),
            (
                &mut w.hovered,
                Color32::from_rgb(58, 62, 72),
                AMBER,
                Color32::WHITE,
            ),
            (&mut w.active, AMBER, AMBER_HOT, INK),
            (&mut w.open, Color32::from_rgb(58, 62, 72), AMBER, TEXT),
        ] {
            wv.bg_fill = fill;
            wv.weak_bg_fill = fill;
            wv.bg_stroke = Stroke::new(1.0, stroke);
            wv.fg_stroke = Stroke::new(1.0, text);
            wv.corner_radius = CornerRadius::ZERO;
            wv.expansion = 0.0;
        }
        use egui::FontFamily::{Monospace, Proportional};
        for (s, size, family) in [
            (TextStyle::Small, 12.0, Proportional),
            (TextStyle::Body, 15.0, Proportional),
            (TextStyle::Button, 15.0, Proportional),
            (TextStyle::Heading, 22.0, Proportional),
            (TextStyle::Monospace, 14.0, Monospace),
        ] {
            style.text_styles.insert(s, FontId::new(size, family));
        }
        ctx.set_global_style(style);
    }

    fn background(&self, painter: &Painter, rect: Rect) {
        // graphite, darker downwards
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(rect.left_top(), GRAPHITE_TOP);
        mesh.colored_vertex(rect.right_top(), GRAPHITE_TOP);
        mesh.colored_vertex(rect.right_bottom(), GRAPHITE_BOTTOM);
        mesh.colored_vertex(rect.left_bottom(), GRAPHITE_BOTTOM);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(Shape::mesh(mesh));

        // a faint diagonal weave
        let weave = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 7));
        let h = rect.height();
        let mut x = rect.left() - h;
        while x < rect.right() {
            painter.line_segment([pos2(x, rect.bottom()), pos2(x + h, rect.top())], weave);
            x += 6.0;
        }

        // two amber stripes across the lower right corner
        for (k, width) in [(0.0, 14.0), (22.0, 5.0)] {
            let a = pos2(rect.right() - 260.0 + k, rect.bottom());
            let b = pos2(rect.right(), rect.bottom() - 260.0 + k);
            painter.add(Shape::convex_polygon(
                vec![a, b, b + vec2(0.0, width), a + vec2(width, 0.0)],
                alpha(AMBER, 40),
                Stroke::NONE,
            ));
        }
    }

    fn header(&self, ui: &mut Ui, title: &str, version: &str) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        let p = ui.painter();

        let name = italic(p, &title.to_uppercase(), 34.0, TEXT);
        let at = pos2(rect.left() + 2.0, rect.top());
        bold(p, at, &name);

        // a chequered strip under the title
        let cell = 6.0;
        let top = at.y + name.size().y + 2.0;
        let cols = ((name.size().x + 40.0) / cell) as usize;
        for c in 0..cols {
            for r in 0..2 {
                if (c + r) % 2 == 0 {
                    let x = rect.left() + c as f32 * cell;
                    let y = top + r as f32 * cell;
                    // fading out to the right
                    let a = (255.0 * (1.0 - c as f32 / cols as f32)) as u8;
                    p.rect_filled(
                        Rect::from_min_size(pos2(x, y), vec2(cell, cell)),
                        0,
                        alpha(TEXT, a),
                    );
                }
            }
        }

        // right: what this is, the version in amber
        let what = italic(p, "LAUNCHER", 15.0, TEXT_DIM);
        let ver = italic(p, &format!("v{version}"), 15.0, AMBER);
        let y = rect.top() + 10.0;
        let vx = rect.right() - ver.size().x - 4.0;
        p.galley(pos2(vx, y), ver, AMBER);
        p.galley(pos2(vx - what.size().x - 8.0, y), what, TEXT_DIM);
    }

    fn tab(&self, ui: &mut Ui, text: &str, size: Vec2, on: bool) -> Response {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let hot = response.hovered() && ui.is_enabled();
        let (fill, stroke, colour) = if on {
            (AMBER, AMBER_HOT, INK)
        } else if hot {
            (alpha(GRAPHITE, 230), AMBER, Color32::WHITE)
        } else {
            (alpha(GRAPHITE, 200), alpha(TEXT_DIM, 160), TEXT)
        };
        let p = ui.painter();
        p.add(Shape::convex_polygon(
            slanted(rect),
            fill,
            Stroke::new(1.0, stroke),
        ));
        let g = italic(p, &text.to_uppercase(), 14.0, colour);
        let at = rect.center() - g.size() / 2.0;
        if on {
            bold(p, at, &g);
        } else {
            p.galley(at, g, colour);
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn panel(&self, painter: &Painter, rect: Rect) {
        let c = 14.0;
        let (l, t, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
        let outline = vec![
            pos2(l, t),
            pos2(r - c, t),
            pos2(r, t + c),
            pos2(r, b),
            pos2(l + c, b),
            pos2(l, b - c),
        ];
        painter.add(Shape::convex_polygon(
            outline,
            Color32::from_rgba_unmultiplied(14, 15, 19, 225),
            Stroke::new(1.0, alpha(TEXT_DIM, 90)),
        ));
        // an amber edge along the top
        painter.hline(l..=r - c, t, Stroke::new(2.0, AMBER));
    }

    fn section(&self, ui: &mut Ui, text: &str) {
        ui.add_space(4.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let p = ui.painter();
        // an amber marker, then the title in capitals
        let mark = Rect::from_min_size(pos2(rect.left(), rect.center().y - 7.0), vec2(5.0, 14.0));
        p.rect_filled(mark, 0, AMBER);
        let g = italic(p, &text.to_uppercase(), 15.0, TEXT);
        let x = mark.right() + 8.0;
        let end = x + g.size().x + 12.0;
        bold(p, pos2(x, rect.center().y - g.size().y / 2.0), &g);
        if end + 20.0 < rect.right() {
            p.hline(
                end..=rect.right(),
                rect.center().y,
                Stroke::new(1.0, alpha(TEXT_DIM, 70)),
            );
        }
        ui.add_space(4.0);
    }

    fn note(&self, ui: &mut Ui, text: &str) {
        ui.label(RichText::new(text).size(13.5).color(TEXT_DIM));
    }

    fn button(&self, ui: &mut Ui, text: &str) -> Response {
        let g = ui
            .painter()
            .layout_no_wrap(text.to_string(), FontId::proportional(15.0), TEXT);
        let (rect, response) =
            ui.allocate_exact_size(vec2(g.size().x + 40.0, 28.0), Sense::click());
        let enabled = ui.is_enabled();
        let hot = response.hovered() && enabled;
        let down = hot && response.is_pointer_button_down_on();
        let (fill, stroke, colour) = if down {
            (AMBER, AMBER_HOT, INK)
        } else if hot {
            (alpha(AMBER, 36), AMBER, Color32::WHITE)
        } else {
            (Color32::from_rgb(40, 43, 51), alpha(TEXT_DIM, 160), TEXT)
        };
        let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
        let p = ui.painter();
        p.add(Shape::convex_polygon(
            slanted(rect),
            dim(fill),
            Stroke::new(1.0, dim(stroke)),
        ));
        p.galley(rect.center() - g.size() / 2.0, g, dim(colour));
        if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        }
    }

    fn big_button(&self, ui: &mut Ui, text: &str, size: Vec2, main: bool) -> Response {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let enabled = ui.is_enabled();
        let hot = response.hovered() && enabled;
        let p = ui.painter();
        let dim = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
        let (fill, stroke, colour) = match (main, hot) {
            (true, false) => (AMBER, AMBER_HOT, INK),
            (true, true) => (AMBER_HOT, Color32::WHITE, INK),
            (false, false) => (Color32::from_rgb(40, 43, 51), alpha(TEXT_DIM, 160), TEXT),
            (false, true) => (alpha(AMBER, 36), AMBER, Color32::WHITE),
        };
        p.add(Shape::convex_polygon(
            slanted(rect),
            dim(fill),
            Stroke::new(1.5, dim(stroke)),
        ));
        let g = italic(p, &text.to_uppercase(), size.y * 0.45, dim(colour));
        let at = rect.center() - g.size() / 2.0;
        if main {
            bold(p, at, &g);
        } else {
            p.galley(at, g, colour);
        }
        if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        }
    }

    fn dialog_title(&self, ui: &mut Ui, text: &str) {
        ui.label(
            RichText::new(text.to_uppercase())
                .size(19.0)
                .italics()
                .color(AMBER),
        );
    }

    fn dialog_frame(&self, ctx: &egui::Context) -> Frame {
        Frame::popup(&ctx.global_style())
            .fill(GRAPHITE)
            .stroke(Stroke::new(1.5, AMBER))
            .corner_radius(0)
            .inner_margin(Margin::same(18))
    }

    fn error_colour(&self) -> Color32 {
        Color32::from_rgb(255, 92, 92)
    }
}

fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Text leaning forward.
fn italic(p: &Painter, text: &str, size: f32, colour: Color32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: FontId::proportional(size),
            color: colour,
            italics: true,
            ..Default::default()
        },
    );
    p.layout_job(job)
}

/// A galley drawn heavier (egui's fonts have no bold): three times, a little apart.
fn bold(p: &Painter, at: Pos2, g: &Arc<Galley>) {
    let w = (g.size().y / 28.0).clamp(0.5, 1.4);
    for dx in [0.0, w / 2.0, w] {
        p.galley(at + vec2(dx, 0.0), g.clone(), Color32::WHITE);
    }
}

/// A box leaning forward.
fn slanted(r: Rect) -> Vec<Pos2> {
    let lean = LEAN.min(r.height() * 0.3);
    vec![
        pos2(r.left() + lean, r.top()),
        pos2(r.right(), r.top()),
        pos2(r.right() - lean, r.bottom()),
        pos2(r.left(), r.bottom()),
    ]
}

/// The window's icon: an amber double chevron on graphite.
pub fn icon() -> egui::IconData {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // two ">" shapes: points within a band around the lines to their tip
            let chevron = |x0: f32| {
                let dx = fx - x0;
                let dy = (fy - 32.0).abs();
                (dx - (16.0 - dy * 0.8)).abs() < 5.0 && dy < 20.0 && dx > -2.0
            };
            let px = if chevron(14.0) || chevron(32.0) {
                AMBER
            } else {
                let t = y as f32 / N as f32;
                let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
                Color32::from_rgb(
                    lerp(GRAPHITE_TOP.r(), GRAPHITE_BOTTOM.r()),
                    lerp(GRAPHITE_TOP.g(), GRAPHITE_BOTTOM.g()),
                    lerp(GRAPHITE_TOP.b(), GRAPHITE_BOTTOM.b()),
                )
            };
            rgba[(y * N + x) * 4..][..4].copy_from_slice(&[px.r(), px.g(), px.b(), 255]);
        }
    }
    egui::IconData {
        rgba,
        width: N as u32,
        height: N as u32,
    }
}
