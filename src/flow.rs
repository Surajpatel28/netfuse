//! The liquid: two streams that meet and fill a vessel. This file decides how
//! much flows and how fast; assets/liquid.frag draws it on the graphics card.
//! Android's match is Flow.java, with the same shader.
use crate::theme;
use eframe::egui::{Color32, PaintCallback, Rect, Ui};
use eframe::{egui_glow, glow, glow::HasContext};
use std::sync::{Arc, Mutex};

pub const MOST: usize = 4;
const SHADER: &str = include_str!("../assets/liquid.frag");

/// Moves to its target like a weight on a spring, so liquid overshoots a little.
#[derive(Clone, Copy, Default)]
struct Spring {
    at: f32,
    speed: f32,
}

impl Spring {
    fn step(&mut self, to: f32, stiff: f32, dt: f32) {
        let damping = 1.5 * stiff.sqrt();
        // Small steps keep it stable after a slow frame.
        for _ in 0..4 {
            self.speed += ((to - self.at) * stiff - self.speed * damping) * dt / 4.0;
            self.at += self.speed * dt / 4.0;
        }
        if (to - self.at).abs() < 0.001 && self.speed.abs() < 0.001 {
            *self = Self { at: to, speed: 0.0 };
        }
    }
}

/// A liquid's colour at the top and further down.
pub type Tint = [Color32; 2];

/// One connection, left to right.
#[derive(Clone, Copy)]
pub struct Source {
    pub x: f32,
    pub color: Tint,
    pub on: bool,
    /// Its part of the combined speed, 0 to 1.
    pub share: f32,
}

pub struct Scene<'a> {
    pub area: Rect,
    /// Where streams start.
    pub top: f32,
    pub vessel: Rect,
    pub sources: &'a [Source],
    /// How full the vessel is.
    pub level: f32,
    /// What is in it: colours from left to right and how much of each.
    pub pool: [(Tint, f32); 3],
}

#[derive(Default)]
pub struct Flow {
    widths: [Spring; MOST],
    phases: [f32; MOST],
    level: Spring,
    cuts: [Spring; 2],
    waves: Spring,
    clock: f32,
    started: bool,
    gpu: Arc<Mutex<Gpu>>,
}

impl Flow {
    /// Draws the scene. True while anything is still moving.
    pub fn show(&mut self, ui: &Ui, scene: &Scene) -> bool {
        let n = scene.sources.len().min(MOST);
        let flowing = scene.sources.iter().any(|s| s.share > 0.0);
        let still = theme::still();
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        let total: f32 = scene.pool.iter().map(|p| p.1).sum::<f32>().max(1e-6);
        let cuts = [scene.pool[0].1 / total, (scene.pool[0].1 + scene.pool[1].1) / total];
        let width = |i: usize| match scene.sources.get(i) {
            Some(s) if s.on => if s.share > 0.0 { 6.0 + 13.0 * s.share.sqrt() } else { 3.5 },
            _ => 0.0,
        };
        if still || !self.started {
            self.started = true;
            let rest = |at| Spring { at, speed: 0.0 };
            self.widths = std::array::from_fn(|i| rest(width(i)));
            self.level = rest(scene.level);
            self.cuts = cuts.map(rest);
        } else {
            for i in 0..MOST {
                self.widths[i].step(width(i), 60.0, dt);
                let share = scene.sources.get(i).map_or(0.0, |s| s.share);
                if share > 0.0 {
                    self.phases[i] = (self.phases[i] + dt * (90.0 + 130.0 * share)) % 6283.185;
                }
            }
            self.level.step(scene.level, 30.0, dt);
            self.cuts.iter_mut().zip(cuts).for_each(|(c, to)| c.step(to, 30.0, dt));
            self.waves.step(flowing as u8 as f32, 8.0, dt);
            self.clock = (self.clock + dt * self.waves.at.clamp(0.0, 1.0)) % 6283.185;
        }

        let widths: Vec<f32> = self.widths[..n].iter().map(|w| w.at.max(0.0)).collect();
        // Streams end side by side, so the joined one is as wide as both.
        let mut x = scene.vessel.center().x - widths.iter().sum::<f32>();
        let a = scene.area.min;
        let mut frame = Frame {
            size: [scene.area.width(), scene.area.height()],
            vessel: [scene.vessel.left() - a.x, scene.vessel.top() - a.y, scene.vessel.right() - a.x, scene.vessel.bottom() - a.y],
            top: scene.top - a.y,
            level: self.level.at.clamp(0.0, 1.02),
            waves: self.waves.at.max(0.0),
            clock: self.clock,
            cuts: self.cuts.map(|c| c.at),
            pool: [0, 1].map(|end| scene.pool.map(|p| rgb(p.0[end]))),
            dark: theme::is_dark(),
            ..Default::default()
        };
        for i in 0..n {
            frame.streams[i] = [scene.sources[i].x - a.x, x + widths[i] - a.x, widths[i], self.phases[i]];
            for end in 0..2 {
                frame.tints[end][i] = rgb(scene.sources[i].color[end]);
            }
            x += widths[i] * 2.0;
        }
        let gpu = self.gpu.clone();
        ui.painter().add(PaintCallback {
            rect: scene.area,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                let view = info.viewport_in_pixels();
                gpu.lock().unwrap().draw(painter.gl(), &frame, [view.left_px as f32, view.from_bottom_px as f32], info.pixels_per_point);
            })),
        });
        let moving = |s: &Spring| s.speed != 0.0;
        !still && (flowing || self.widths.iter().chain(&self.cuts).any(moving) || moving(&self.level) || moving(&self.waves))
    }
}

fn rgb(c: Color32) -> [f32; 3] {
    [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0)
}

#[derive(Default)]
struct Frame {
    size: [f32; 2],
    vessel: [f32; 4],
    top: f32,
    level: f32,
    waves: f32,
    clock: f32,
    cuts: [f32; 2],
    streams: [[f32; 4]; MOST],
    tints: [[[f32; 3]; MOST]; 2],
    pool: [[[f32; 3]; 3]; 2],
    dark: bool,
}

#[derive(Default)]
enum Gpu {
    #[default]
    New,
    Ready { program: glow::Program, shape: glow::VertexArray },
    /// Very old graphics: the app works the same, without the liquid.
    Unsupported,
}

impl Gpu {
    fn draw(&mut self, gl: &glow::Context, f: &Frame, corner: [f32; 2], scale: f32) {
        if matches!(self, Gpu::New) {
            *self = match unsafe { build(gl) } {
                Ok((program, shape)) => Gpu::Ready { program, shape },
                Err(e) => {
                    eprintln!("liquid: {e}");
                    Gpu::Unsupported
                }
            };
        }
        let Gpu::Ready { program, shape } = self else { return };
        unsafe {
            gl.use_program(Some(*program));
            let at = |name: &str| gl.get_uniform_location(*program, name);
            gl.uniform_3_f32(at("u_view").as_ref(), corner[0], corner[1], scale);
            gl.uniform_2_f32_slice(at("u_size").as_ref(), &f.size);
            gl.uniform_4_f32_slice(at("u_vessel").as_ref(), &f.vessel);
            gl.uniform_4_f32(at("u_state").as_ref(), f.top, f.level, f.waves, f.clock);
            gl.uniform_2_f32_slice(at("u_cuts").as_ref(), &f.cuts);
            gl.uniform_4_f32_slice(at("u_stream").as_ref(), f.streams.as_flattened());
            gl.uniform_3_f32_slice(at("u_tint").as_ref(), f.tints[0].as_flattened());
            gl.uniform_3_f32_slice(at("u_tint_low").as_ref(), f.tints[1].as_flattened());
            gl.uniform_3_f32_slice(at("u_pool").as_ref(), f.pool[0].as_flattened());
            gl.uniform_3_f32_slice(at("u_pool_low").as_ref(), f.pool[1].as_flattened());
            gl.uniform_1_f32(at("u_dark").as_ref(), f.dark as u8 as f32);
            gl.uniform_4_f32(at("u_ground").as_ref(), 0.0, 0.0, 0.0, 0.0);
            gl.bind_vertex_array(Some(*shape));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
        }
    }
}

unsafe fn build(gl: &glow::Context) -> Result<(glow::Program, glow::VertexArray), String> {
    unsafe {
        let version = egui_glow::ShaderVersion::get(gl);
        let modern = version.is_new_shader_interface();
        let vertex = format!("{}{} vec2 a_at;\nvoid main() {{ gl_Position = vec4(a_at, 0.0, 1.0); }}", version.version_declaration(), if modern { "in" } else { "attribute" });
        let fragment = format!("{}{}{SHADER}", version.version_declaration(), if modern { "#define MODERN\n" } else { "" });
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let s = gl.create_shader(kind)?;
            gl.shader_source(s, &source);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                return Err(gl.get_shader_info_log(s));
            }
            gl.attach_shader(program, s);
            gl.delete_shader(s);
        }
        gl.bind_attrib_location(program, 0, "a_at");
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        // One triangle that covers everything.
        let shape = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(shape));
        let corners: Vec<u8> = [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
        let buffer = gl.create_buffer()?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &corners, glow::STATIC_DRAW);
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        Ok((program, shape))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn springs_settle() {
        for dt in [0.004, 0.016, 0.1] {
            let mut s = Spring::default();
            let mut most = 0f32;
            for _ in 0..(6.0 / dt) as u32 {
                s.step(1.0, 60.0, dt);
                most = most.max(s.at);
            }
            assert!(s.at == 1.0 && s.speed == 0.0 && most < 1.2, "{dt}: {} {most}", s.at);
        }
    }
}
