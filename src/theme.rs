//! Visual language: coloured liquid in clear glass, on a pale sea-glass ground.
//! Each connection owns one colour. Liquid only moves when data does.
use eframe::egui::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

static DARK: AtomicBool = AtomicBool::new(false);

fn pick(light: Color32, dark: Color32) -> Color32 {
    if DARK.load(Relaxed) { dark } else { light }
}

pub fn ink() -> Color32 {
    pick(Color32::from_rgb(18, 52, 59), Color32::from_rgb(228, 241, 242))
}
pub fn soft() -> Color32 {
    pick(Color32::from_rgb(70, 101, 108), Color32::from_rgb(154, 184, 190))
}
pub fn alert() -> Color32 {
    pick(Color32::from_rgb(168, 36, 52), Color32::from_rgb(255, 150, 160))
}
/// Lower edge of the ground, and what liquid is thinned with.
fn mist() -> Color32 {
    pick(Color32::from_rgb(220, 233, 234), Color32::from_rgb(10, 32, 39))
}
fn ground_top() -> Color32 {
    pick(Color32::from_rgb(238, 245, 245), Color32::from_rgb(17, 48, 57))
}
fn tank_glass() -> Color32 {
    pick(Color32::from_rgb(243, 248, 248), Color32::from_rgb(20, 56, 66))
}
/// White light on glass; night glass catches much less of it.
fn shine(alpha: f32) -> Color32 {
    Color32::from_white_alpha((alpha * if DARK.load(Relaxed) { 0.28 } else { 1.0 }) as u8)
}
pub fn field() -> Color32 {
    pick(Color32::from_white_alpha(190), Color32::from_black_alpha(80))
}

const RASPBERRY: Color32 = Color32::from_rgb(222, 62, 118);
const LAGOON: Color32 = Color32::from_rgb(10, 142, 160);
const SPARE: [Color32; 3] = [LAGOON, Color32::from_rgb(98, 88, 205), Color32::from_rgb(214, 134, 20)];

pub const TUBE: f32 = 30.0;

/// Raspberry is the phone; other links take the remaining colours.
pub fn link_color(is_phone: bool, nth_other: usize) -> Color32 {
    if is_phone { RASPBERRY } else { SPARE[nth_other % SPARE.len()] }
}

pub fn install(ctx: &Context, dark: bool) {
    let mut fonts = FontDefinitions::default();
    let varela = FontData::from_static(include_bytes!("../assets/VarelaRound-Regular.ttf"));
    fonts.font_data.insert("varela".into(), Arc::new(varela));
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "varela".into());
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        s.visuals.selection.bg_fill = LAGOON.gamma_multiply(0.35);
        s.visuals.selection.stroke = Stroke::new(1.5, LAGOON);
        s.visuals.window_corner_radius = CornerRadius::same(10);
        s.spacing.item_spacing = vec2(10.0, 4.0);
        for (_, font) in s.text_styles.iter_mut() {
            font.size = 15.0;
        }
    });
    set_dark(ctx, dark);
}

pub fn set_dark(ctx: &Context, dark: bool) {
    DARK.store(dark, Relaxed);
    ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });
    ctx.all_styles_mut(|s| s.visuals.override_text_color = Some(ink()));
}

/// False when the user has turned animations off in Windows.
pub fn motion_allowed() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
    let mut on: i32 = 1;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    on != 0
}

pub fn background(p: &Painter, rect: Rect) {
    let mut m = Mesh::default();
    let (top, low) = (ground_top(), mist());
    for (pos, c) in [(rect.left_top(), top), (rect.right_top(), top), (rect.left_bottom(), low), (rect.right_bottom(), low)] {
        m.colored_vertex(pos, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    p.add(Shape::mesh(m));
}

/// Coloured light falling through a tube onto the ground behind it.
pub fn glow(p: &Painter, center: Pos2, radius: f32, color: Color32) {
    const STEPS: u32 = 40;
    const RINGS: u32 = 8;
    let mut m = Mesh::default();
    m.colored_vertex(center, color);
    for ring in 1..=RINGS {
        let t = ring as f32 / RINGS as f32;
        let c = color.gamma_multiply(1.0 - t * t * (3.0 - 2.0 * t));
        for i in 0..STEPS {
            m.colored_vertex(center + Vec2::angled(i as f32 / STEPS as f32 * std::f32::consts::TAU) * radius * t, c);
        }
    }
    let at = |ring: u32, i: u32| 1 + (ring - 1) * STEPS + i % STEPS;
    for i in 0..STEPS {
        m.add_triangle(0, at(1, i), at(1, i + 1));
        for r in 1..RINGS {
            m.add_triangle(at(r, i), at(r + 1, i), at(r + 1, i + 1));
            m.add_triangle(at(r, i), at(r + 1, i + 1), at(r, i + 1));
        }
    }
    p.add(Shape::mesh(m));
}

/// An S-shaped run that leaves and arrives vertically, then drops `tail` more.
pub fn tube_path(from: Pos2, to: Pos2, tail: f32) -> Vec<Pos2> {
    let bend = vec2(0.0, (to.y - from.y) * 0.62);
    let curve = epaint::CubicBezierShape::from_points_stroke(
        [from, from + bend, to - bend, to],
        false,
        Color32::TRANSPARENT,
        Stroke::NONE,
    );
    let mut path: Vec<Pos2> = (0..=56).map(|i| curve.sample(i as f32 / 56.0)).collect();
    path.push(to + vec2(0.0, tail));
    path
}

fn sides(path: &[Pos2], width: f32) -> (Vec<Pos2>, Vec<Pos2>) {
    (0..path.len())
        .map(|i| {
            let d = (path[(i + 1).min(path.len() - 1)] - path[i.saturating_sub(1)]).normalized();
            let n = vec2(-d.y, d.x) * width / 2.0;
            (path[i] + n, path[i] - n)
        })
        .unzip()
}

fn ribbon(p: &Painter, path: &[Pos2], width: f32, color: impl Fn(f32) -> Color32) {
    let (a, b) = sides(path, width);
    let mut m = Mesh::default();
    for i in 0..path.len() {
        let c = color(i as f32 / (path.len() - 1) as f32);
        m.colored_vertex(a[i], c);
        m.colored_vertex(b[i], c);
    }
    for i in 0..path.len() as u32 - 1 {
        m.add_triangle(i * 2, i * 2 + 1, i * 2 + 2);
        m.add_triangle(i * 2 + 1, i * 2 + 2, i * 2 + 3);
    }
    p.add(Shape::mesh(m));
}

/// One glass tube. `fill` is 0 when dry and 1 when full; `phase` moves the liquid.
pub fn tube(p: &Painter, path: &[Pos2], color: Color32, fill: f32, phase: f32, faint: bool) {
    let k = if faint { 0.4 } else { 1.0 };
    ribbon(p, path, TUBE, |_| shine(120.0 * k));
    if fill > 0.01 {
        let width = 4.0 + (TUBE - 10.0) * fill.min(1.0);
        let shade = |t: f32| {
            let crest = (t * 20.0 - phase).sin().max(0.0).powi(3);
            color.lerp_to_gamma(Color32::WHITE, 0.10 + 0.32 * crest)
        };
        ribbon(p, path, width, shade);
        // Anti-aliased edges, since a bare mesh has hard ones.
        let (a, b) = sides(path, width);
        p.add(Shape::line(a, Stroke::new(1.5, color)));
        p.add(Shape::line(b, Stroke::new(1.5, color)));
    }
    let (a, b) = sides(path, TUBE);
    let wall = ink().gamma_multiply(0.20 * k);
    p.add(Shape::line(a, Stroke::new(1.2, wall)));
    p.add(Shape::line(b, Stroke::new(1.2, wall)));
    // The long highlight that makes it read as glass.
    let (glint, _) = sides(path, TUBE - 9.0);
    p.add(Shape::line(glint, Stroke::new(2.0, shine(190.0 * k))));
}

/// The tank. `parts` holds each link's colour and share of the liquid.
pub fn tank(p: &Painter, rect: Rect, level: f32, parts: &[(Color32, f32)], phase: Option<f32>) {
    const R: f32 = 24.0;
    p.add(Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(34) }.as_shape(rect, R));
    p.rect_filled(rect, R, tank_glass());
    if level > 0.0 && !parts.is_empty() {
        let inner = rect.shrink(3.0);
        let r = R - 3.0;
        // How far the rounded corner cuts in at this x.
        let cut = |x: f32| {
            let d = (r - (x - inner.left()).min(inner.right() - x)).clamp(0.0, r);
            r - (r * r - d * d).sqrt()
        };
        let surface = inner.bottom() - inner.height() * level.clamp(0.0, 1.0);
        let mut m = Mesh::default();
        let mut crest = vec![];
        let count = (inner.width() / 4.0).ceil() as u32;
        for i in 0..=count {
            let t = i as f32 / count as f32;
            let x = inner.left() + inner.width() * t;
            let wave = phase.map_or(0.0, |ph| (x * 0.025 + ph).sin() * 2.5 + (x * 0.011 - ph * 0.7).sin() * 1.5);
            let bottom = inner.bottom() - cut(x);
            let top = (surface + wave).clamp(inner.top() + cut(x), bottom);
            let c = blend(parts, t);
            // Pale enough that ink text on top always stays readable.
            m.colored_vertex(pos2(x, top), mist().lerp_to_gamma(c, 0.34));
            m.colored_vertex(pos2(x, bottom), mist().lerp_to_gamma(c, 0.50));
            crest.push(pos2(x, top));
        }
        for i in 0..count {
            m.add_triangle(i * 2, i * 2 + 1, i * 2 + 2);
            m.add_triangle(i * 2 + 1, i * 2 + 2, i * 2 + 3);
        }
        p.add(Shape::mesh(m));
        p.add(Shape::line(crest, Stroke::new(1.5, shine(200.0))));
    }
    p.rect_stroke(rect, R, Stroke::new(1.2, ink().gamma_multiply(0.20)), StrokeKind::Inside);
    p.rect_stroke(rect.shrink(2.5), R - 2.5, Stroke::new(1.8, shine(210.0)), StrokeKind::Inside);
}

/// Colour at `t` across the tank, with a soft border between neighbours.
fn blend(parts: &[(Color32, f32)], t: f32) -> Color32 {
    let mut edge = 0.0;
    let mut color = parts[0].0;
    for pair in parts.windows(2) {
        edge += pair[0].1;
        color = color.lerp_to_gamma(pair[1].0, ((t - edge) / 0.16 + 0.5).clamp(0.0, 1.0));
    }
    color
}

pub fn valve(ui: &mut Ui, on: &mut bool, color: Color32, label: &str) -> Response {
    let (rect, mut r) = ui.allocate_exact_size(vec2(52.0, 28.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(Id::unique(("hit", label)), rect));
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, label));
    let t = ui.ctx().animate_bool_with_time(r.id, *on, 0.2);
    let p = ui.painter();
    p.rect_filled(rect, 14.0, pick(Color32::from_rgb(158, 180, 184), Color32::from_rgb(68, 100, 108)).lerp_to_gamma(color, t));
    let x = lerp(rect.left() + 14.0..=rect.right() - 14.0, t);
    p.circle_filled(pos2(x, rect.center().y), 10.5, Color32::WHITE);
    focus_ring(p, rect, 14.0, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn button(ui: &mut Ui, text: &str, width: f32, solid: bool) -> Response {
    sized_button(ui, text, vec2(width, 44.0), solid)
}

/// A quiet button just wide enough for its text.
pub fn small(ui: &mut Ui, text: &str) -> Response {
    let width = ui.painter().layout_no_wrap(text.into(), FontId::proportional(14.0), ink()).size().x;
    sized_button(ui, text, vec2(width + 28.0, 32.0), false)
}

fn sized_button(ui: &mut Ui, text: &str, size: Vec2, solid: bool) -> Response {
    let enabled = ui.is_enabled();
    let (rect, r) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(Id::unique(("hit", text)), rect));
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    let hover = ui.ctx().animate_bool_with_time(r.id, enabled && r.hovered(), 0.12);
    let (fill, ink) = if solid {
        (ink().lerp_to_gamma(LAGOON, hover * 0.5), pick(Color32::WHITE, Color32::from_rgb(12, 38, 45)))
    } else {
        (shine(150.0 + 105.0 * hover), ink())
    };
    let radius = size.y / 2.0;
    let p = ui.painter();
    let shown = if enabled && r.is_pointer_button_down_on() { rect.shrink(1.0) } else { rect };
    p.rect_filled(shown, radius, fill);
    p.text(shown.center(), Align2::CENTER_CENTER, text, FontId::proportional(if size.y < 40.0 { 14.0 } else { 16.0 }), ink);
    focus_ring(p, rect, radius, &r);
    r.on_hover_cursor(if enabled { CursorIcon::PointingHand } else { CursorIcon::Default })
}

/// Two options side by side; `second` says whether the right one is chosen.
pub fn choice(ui: &mut Ui, options: [&str; 2], second: &mut bool) -> bool {
    const HALF: Vec2 = vec2(58.0, 28.0);
    let (rect, _) = ui.allocate_exact_size(vec2(HALF.x * 2.0, HALF.y), Sense::hover());
    ui.painter().rect_filled(rect, 14.0, shine(150.0));
    let mut changed = false;
    for (i, text) in options.into_iter().enumerate() {
        let half = Rect::from_min_size(rect.min + vec2(HALF.x * i as f32, 0.0), HALF);
        let r = ui.interact(half, ui.scope_id().with(("choice", text)), Sense::click());
        #[cfg(test)]
        ui.data_mut(|d| d.insert_temp(Id::unique(("hit", text)), half));
        let this = i == 1;
        if r.clicked() && *second != this {
            *second = this;
            changed = true;
        }
        let on = *second == this;
        r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, text));
        if on {
            ui.painter().rect_filled(half, 14.0, LAGOON);
        }
        let color = if on { Color32::WHITE } else if r.hovered() { ink() } else { soft() };
        ui.painter().text(half.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), color);
        focus_ring(ui.painter(), half, 14.0, &r);
        r.on_hover_cursor(CursorIcon::PointingHand);
    }
    changed
}

fn focus_ring(p: &Painter, rect: Rect, radius: f32, r: &Response) {
    if r.has_focus() {
        p.rect_stroke(rect.expand(3.0), radius + 3.0, Stroke::new(2.0, ink()), StrokeKind::Outside);
    }
}

/// A small glass vial showing how much of a file has arrived.
pub fn vial(ui: &mut Ui, level: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 32.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 5.0, shine(150.0));
    if level > 0.0 {
        let mut liquid = rect.shrink(2.0);
        liquid.min.y = liquid.max.y - (liquid.height() * level.min(1.0)).max(5.0);
        p.rect_filled(liquid, 3.0, color);
    }
    p.rect_stroke(rect, 5.0, Stroke::new(1.0, ink().gamma_multiply(0.3)), StrokeKind::Inside);
}

pub fn done_color() -> Color32 {
    LAGOON
}

pub fn window_handle(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Makes the Windows 11 title bar continue the background.
pub fn tint_title_bar(window: isize) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let bgr = |c: Color32| c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
    // Caption (35) and title text (36) colours. Older Windows ignores them.
    for (attribute, color) in [(35, bgr(ground_top())), (36, bgr(ink()))] {
        unsafe { DwmSetWindowAttribute(window as _, attribute, (&color as *const u32).cast(), 4) };
    }
}

/// The download list's strip of glass along the right edge.
pub fn pane(p: &Painter, rect: Rect) {
    p.rect_filled(rect, 0.0, shine(105.0));
    p.vline(rect.left(), rect.y_range(), Stroke::new(1.0, ink().gamma_multiply(0.12)));
}

#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    Pause,
    Play,
    Folder,
    Dots,
}

/// A bare symbol that gains a background only under the pointer.
pub fn icon(ui: &mut Ui, glyph: Glyph, label: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    #[cfg(test)]
    ui.data_mut(|d| d.insert_temp(Id::unique(("hit", label)), rect));
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let hover = ui.ctx().animate_bool_with_time(r.id, r.hovered(), 0.12);
    let p = ui.painter();
    p.circle_filled(rect.center(), 15.0, ink().gamma_multiply(0.12 * hover));
    let c = rect.center();
    let color = soft().lerp_to_gamma(ink(), hover);
    match glyph {
        Glyph::Pause => {
            for x in [-3.5, 3.5] {
                p.rect_filled(Rect::from_center_size(c + vec2(x, 0.0), vec2(3.5, 12.0)), 1.5, color);
            }
        }
        Glyph::Play => {
            let points = vec![c + vec2(-4.0, -6.5), c + vec2(7.0, 0.0), c + vec2(-4.0, 6.5)];
            p.add(Shape::convex_polygon(points, color, Stroke::new(1.0, color)));
        }
        Glyph::Folder => {
            p.rect_filled(Rect::from_min_size(c + vec2(-7.5, -6.0), vec2(7.0, 5.0)), 1.5, color);
            p.rect_filled(Rect::from_min_size(c + vec2(-7.5, -3.5), vec2(15.0, 10.0)), 2.0, color);
        }
        Glyph::Dots => {
            for x in [-5.0, 0.0, 5.0] {
                p.circle_filled(c + vec2(x, 0.0), 1.7, color);
            }
        }
    }
    focus_ring(p, rect.shrink(2.0), 13.0, &r);
    if glyph == Glyph::Dots { r } else { r.on_hover_text(label) }.on_hover_cursor(CursorIcon::PointingHand)
}
