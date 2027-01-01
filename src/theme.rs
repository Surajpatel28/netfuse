//! Every colour, size and font of the Windows app, and the few controls made
//! from them. Android's match is Look.java. The liquid itself is in flow.rs.
//! Coral to magenta is always the phone, turquoise to cobalt is always Wi-Fi,
//! and violet, where they meet, is both together.
use eframe::egui::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

static DARK: AtomicBool = AtomicBool::new(false);
static STILL: AtomicBool = AtomicBool::new(false);

macro_rules! colors {
    ($($(#[$doc:meta])* $name:ident $light:literal $dark:literal;)*) => {$(
        $(#[$doc])*
        pub fn $name() -> Color32 {
            let c: u32 = if DARK.load(Relaxed) { $dark } else { $light };
            Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
        }
    )*};
}

colors! {
    // name    light     dark
    ground     0xE9EDFB  0x0C1233;
    /// The side pane, the link box and menus.
    surface    0xFAFBFF  0x151D49;
    /// Secondary buttons.
    control    0xD9DFF6  0x29336B;
    /// The chosen segment and the empty progress track.
    track      0xC8D0EE  0x38437F;
    border     0x6C76A6  0x7C87BE;
    ink        0x141A42  0xF1F3FF;
    soft       0x4B5484  0xB0B9E2;
    /// Where the two streams meet: the main button, and what is selected.
    both       0x5B35E0  0xA48DFF;
    on_both    0xFFFFFF  0x0C1233;
    // Each connection: its flat colour, then its liquid from top to bottom.
    phone      0xE62E68  0xFF6480;
    phone_top  0xFF7347  0xFF8F5E;
    phone_low  0xDB1478  0xFF2F8E;
    wifi       0x1580D2  0x38B6F2;
    wifi_top   0x10BDB6  0x2FE6CD;
    wifi_low   0x2250E4  0x3670FF;
    /// Any other connection, such as a network cable.
    other      0xC47A00  0xFFBE45;
    other_top  0xF5AE1C  0xFFD65C;
    other_low  0xD96A0A  0xFF9326;
    switch_off 0x7F88B0  0x59649C;
}

pub const BODY: f32 = 15.0;
pub const NOTE: f32 = 14.0;
pub const HEADING: f32 = 18.0;
pub const SPEED: f32 = 68.0;

pub const CONTROL_RADIUS: f32 = 22.0;
pub const FILE_BAR: (f32, f32) = (4.0, 2.0); // height, radius
/// Height of buttons, and the least size of anything clickable.
pub const TOUCH: f32 = 44.0;
/// Height of the link box.
pub const BOX: f32 = 56.0;
pub const SWITCH: Vec2 = vec2(56.0, 30.0);
pub const ROW: f32 = 56.0;
const EASE: f32 = 0.2; // seconds

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn text(s: impl Into<String>) -> RichText {
    RichText::new(s).font(regular(BODY)).color(ink())
}

pub fn label(s: impl Into<String>) -> RichText {
    RichText::new(s).font(semibold(BODY)).color(ink())
}

pub fn note(s: impl Into<String>) -> RichText {
    RichText::new(s).font(regular(NOTE)).color(soft())
}

pub fn install(ctx: &Context, dark: bool) {
    STILL.store(!motion_allowed(), Relaxed);
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    // Both files have their digits set to one width, so numbers don't jump.
    for (name, family, bytes) in [
        ("sans", FontFamily::Proportional, &include_bytes!("../assets/InstrumentSans-Regular.ttf")[..]),
        ("sans-semibold", FontFamily::Name("semibold".into()), &include_bytes!("../assets/InstrumentSans-SemiBold.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
        let mut list = vec![name.to_string()];
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        s.interaction.selectable_labels = false;
        s.spacing.item_spacing = vec2(12.0, 0.0);
        s.spacing.button_padding = vec2(12.0, 12.0);
        s.spacing.interact_size.y = TOUCH;
        for (_, font) in s.text_styles.iter_mut() {
            *font = regular(BODY);
        }
    });
    set_dark(ctx, dark);
}

pub fn set_dark(ctx: &Context, dark: bool) {
    DARK.store(dark, Relaxed);
    ctx.set_theme(if dark { Theme::Dark } else { Theme::Light });
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.override_text_color = Some(ink());
        v.panel_fill = ground();
        v.window_fill = surface();
        v.window_stroke = Stroke::new(1.0, track());
        v.window_shadow = Shadow::NONE;
        v.popup_shadow = Shadow::NONE;
        v.menu_corner_radius = CornerRadius::same(14);
        v.selection.bg_fill = track();
        v.selection.stroke = Stroke::new(1.0, ink());
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.bg_fill = control();
            w.weak_bg_fill = control();
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.0, ink());
            w.corner_radius = CornerRadius::same(10);
            w.expansion = 0.0;
        }
        v.widgets.active.bg_stroke = Stroke::new(2.0, ink()); // also the focused menu item
    });
}

pub fn is_dark() -> bool {
    DARK.load(Relaxed)
}

/// True when the user wants no animations.
pub fn still() -> bool {
    STILL.load(Relaxed)
}

/// False when the user has turned animations off in Windows.
fn motion_allowed() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
    let mut on: i32 = 1;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut on as *mut i32).cast(), 0) };
    on != 0
}

fn ease(ctx: &Context, id: Id, value: f32) -> f32 {
    ctx.animate_value_with_time(id, value, if STILL.load(Relaxed) { 0.0 } else { EASE })
}

/// A flat bar. Each part is a colour and its share of the whole width.
pub fn bar(ui: &Ui, rect: Rect, id: Id, radius: f32, empty: Color32, parts: &[(Color32, f32)]) {
    let p = ui.painter();
    p.rect_filled(rect, radius, empty);
    let ends: Vec<f32> = parts.iter().enumerate().scan(0.0, |x, (i, part)| {
        *x += ease(ui.ctx(), id.with(i), part.1);
        Some(rect.left() + rect.width() * x.min(1.0))
    }).collect();
    let last = ends.last().copied().unwrap_or(rect.left());
    let mut from = rect.left();
    for (&(color, _), &to) in parts.iter().zip(&ends) {
        if to - from > 0.05 {
            let r = radius as u8;
            let (left, right) = (if from == rect.left() { r } else { 0 }, if to >= last - 0.05 { r } else { 0 });
            let piece = Rect::from_x_y_ranges(from..=to, rect.y_range());
            p.rect_filled(piece, CornerRadius { nw: left, sw: left, ne: right, se: right }, color);
        }
        from = to;
    }
}

/// Remembers where a control was drawn, for the tests to click.
fn mark(_ui: &Ui, _label: &str, _rect: Rect) {
    #[cfg(test)]
    _ui.data_mut(|d| d.insert_temp(Id::unique(("hit", _label)), _rect));
}

fn focus(ui: &Ui, rect: Rect, radius: f32, r: &Response) {
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), radius + 2.0, Stroke::new(2.0, ink()), StrokeKind::Outside);
    }
}

pub fn switch(ui: &mut Ui, on: &mut bool, color: Color32, name: &str) -> Response {
    let (area, mut r) = ui.allocate_exact_size(vec2(SWITCH.x, TOUCH), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    mark(ui, name, area);
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), *on, name));
    let rect = Rect::from_center_size(area.center(), SWITCH);
    let t = ease(ui.ctx(), r.id, *on as u8 as f32);
    let half = SWITCH.y / 2.0;
    ui.painter().rect_filled(rect, half, switch_off().lerp_to_gamma(color, t));
    let x = lerp(rect.left() + half..=rect.right() - half, t);
    ui.painter().circle_filled(pos2(x, rect.center().y), half - 4.0, ground());
    focus(ui, rect, half, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A button as wide as its text. `primary` is for the one main action.
pub fn button(ui: &mut Ui, name: &str, primary: bool) -> Response {
    let enabled = ui.is_enabled();
    let (fill, color) = if primary { (both(), on_both()) } else { (control(), ink()) };
    let galley = ui.painter().layout_no_wrap(name.into(), semibold(BODY), color);
    let size = vec2(galley.size().x + 32.0, TOUCH);
    let (rect, r) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    mark(ui, name, rect);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let fill = if enabled && r.is_pointer_button_down_on() {
        fill.lerp_to_gamma(color, 0.18)
    } else if enabled && r.hovered() {
        fill.lerp_to_gamma(color, 0.09)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, CONTROL_RADIUS, fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    focus(ui, rect, CONTROL_RADIUS, &r);
    if enabled { r.on_hover_cursor(CursorIcon::PointingHand) } else { r }
}

pub fn text_button(ui: &mut Ui, name: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(name.into(), regular(BODY), ink());
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x, TOUCH), Sense::click());
    mark(ui, name, rect);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
    let at = rect.center() - galley.size() / 2.0;
    let y = at.y + galley.size().y;
    ui.painter().galley(at, galley, ink());
    ui.painter().hline(rect.x_range(), y, Stroke::new(if r.hovered() { 2.0 } else { 1.0 }, ink()));
    focus(ui, rect.shrink2(vec2(-2.0, 8.0)), 4.0, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// Two options side by side; `second` says whether the right one is chosen.
pub fn choice(ui: &mut Ui, options: [&str; 2], second: &mut bool) -> bool {
    const HALF: f32 = 64.0;
    let (rect, _) = ui.allocate_exact_size(vec2(HALF * 2.0, TOUCH), Sense::hover());
    let mut changed = false;
    for (i, name) in options.into_iter().enumerate() {
        let half = Rect::from_min_size(rect.min + vec2(HALF * i as f32, 0.0), vec2(HALF, TOUCH));
        let r = ui.interact(half, ui.scope_id().with(("choice", name)), Sense::click());
        mark(ui, name, half);
        let this = i == 1;
        if r.clicked() && *second != this {
            *second = this;
            changed = true;
        }
        let on = *second == this;
        r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
        if on {
            ui.painter().rect_filled(half.shrink(4.0), CONTROL_RADIUS - 4.0, track());
        }
        let (font, color) = if on { (semibold(BODY), ink()) } else { (regular(BODY), if r.hovered() { ink() } else { soft() }) };
        ui.painter().text(half.center(), Align2::CENTER_CENTER, name, font, color);
        focus(ui, half.shrink(2.0), CONTROL_RADIUS - 2.0, &r);
        r.on_hover_cursor(CursorIcon::PointingHand);
    }
    ui.painter().rect_stroke(rect, CONTROL_RADIUS, Stroke::new(1.0, border()), StrokeKind::Inside);
    changed
}

/// A heading that switches what is below it.
pub fn tab(ui: &mut Ui, name: &str, on: bool) -> Response {
    let galley = ui.painter().layout_no_wrap(name.into(), semibold(HEADING), ink());
    let (rect, r) = ui.allocate_exact_size(vec2(galley.size().x, TOUCH), Sense::click());
    mark(ui, name, rect);
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
    let t = ease(ui.ctx(), r.id, if on { 1.0 } else if r.hovered() { 0.5 } else { 0.0 });
    ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, soft().lerp_to_gamma(ink(), t));
    let line = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 5.0), vec2(rect.width() * if on { t } else { 0.0 }, 3.0));
    ui.painter().rect_filled(line, 1.5, both());
    focus(ui, rect.expand2(vec2(4.0, -4.0)), 8.0, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// The link box, as wide as it can be, with its one button inside. Returns the
/// text field and whether the button was pressed.
pub fn link_box(ui: &mut Ui, value: &mut String, hint: &str, action: &str) -> (Response, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), BOX), Sense::hover());
    let back = ui.painter().add(Shape::Noop);
    let width = ui.painter().layout_no_wrap(action.into(), semibold(BODY), ink()).size().x + 32.0;
    let (field, rest) = rect.split_left_right_at_x(rect.right() - width - 6.0);
    let edit = TextEdit::singleline(value)
        .hint_text(text(hint).color(soft()))
        .font(regular(BODY))
        .frame(Frame::NONE.inner_margin(Margin { left: 24, right: 12, top: 18, bottom: 18 }))
        .align(Align2::LEFT_CENTER)
        .desired_width(field.width());
    let r = ui.put(field, edit);
    let (line, color) = if r.has_focus() { (2.0, both()) } else { (1.0, border()) };
    ui.painter().set(back, epaint::RectShape::new(rect, BOX / 2.0, surface(), Stroke::new(line, color), StrokeKind::Inside));
    let place = Rect::from_center_size(pos2(rest.left() + width / 2.0, rect.center().y), vec2(width, TOUCH));
    let pressed = button(&mut ui.new_child(UiBuilder::new().max_rect(place)), action, true).clicked();
    (r, pressed)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    Pause,
    Play,
    Folder,
    Dots,
    Close,
}

/// A bare symbol. `name` is what screen readers say, and the tooltip.
pub fn icon(ui: &mut Ui, glyph: Glyph, name: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(TOUCH), Sense::click());
    mark(ui, name, rect);
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let p = ui.painter();
    if r.hovered() {
        p.rect_filled(rect.shrink(3.0), CONTROL_RADIUS, control());
    }
    let (c, color) = (rect.center(), ink());
    match glyph {
        Glyph::Pause => {
            for x in [-4.0, 4.0] {
                p.rect_filled(Rect::from_center_size(c + vec2(x, 0.0), vec2(4.0, 14.0)), 1.0, color);
            }
        }
        Glyph::Play => {
            let points = vec![c + vec2(-5.0, -7.5), c + vec2(8.0, 0.0), c + vec2(-5.0, 7.5)];
            p.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Glyph::Folder => {
            let line = Stroke::new(1.6, color);
            let at = |x: f32, y: f32| c + vec2(x, y);
            p.add(Shape::closed_line(vec![at(-8.5, -6.5), at(-2.5, -6.5), at(-0.5, -4.0), at(8.5, -4.0), at(8.5, 7.0), at(-8.5, 7.0)], line));
        }
        Glyph::Close => {
            for y in [-5.5, 5.5] {
                p.line_segment([c + vec2(-5.5, y), c + vec2(5.5, -y)], Stroke::new(2.0, color));
            }
        }
        Glyph::Dots => {
            for x in [-6.0, 0.0, 6.0] {
                p.circle_filled(c + vec2(x, 0.0), 2.0, color);
            }
        }
    }
    focus(ui, rect.shrink(4.0), CONTROL_RADIUS, &r);
    if glyph == Glyph::Dots { r } else { r.on_hover_text(name) }.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn window_handle(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match cc.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Gives the Windows 11 title bar the background's colour.
pub fn tint_title_bar(window: isize) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let bgr = |c: Color32| c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
    // Dark buttons (20), caption (35) and title text (36). Older Windows ignores them.
    for (attribute, value) in [(20, DARK.load(Relaxed) as u32), (35, bgr(ground())), (36, bgr(ink()))] {
        unsafe { DwmSetWindowAttribute(window as _, attribute, (&value as *const u32).cast(), 4) };
    }
}
