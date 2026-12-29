//! Zustand und Bewegung der Sanduhr. Gezeichnet wird sie von der Grafikkarte (`sanduhr.wgsl`).
use eframe::egui::{self, Color32, Pos2, Rect};
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor, wgpu};
use std::collections::VecDeque;
use std::f32::consts::PI;
use std::time::{Duration, Instant};

const SAMPLES: usize = 64;
const SAMPLE: Duration = Duration::from_millis(500);
const HEAD: usize = 28;
const FLOATS: usize = HEAD + SAMPLES;

/// Was die Sanduhr gerade zeigen soll.
#[derive(Clone, Copy, PartialEq)]
pub enum Mood {
    /// Nichts zu tun, wartet auf eine Datei.
    Idle,
    /// Lädt mit so vielen Byte pro Sekunde.
    Loading(u64),
    Paused,
    Done,
    NoVpn,
}

pub struct Scene {
    mood: Mood,
    shown: Option<[u8; 20]>,
    part: f32,
    flip: f32,
    burst: f32,
    wave: f32,
    stream: f32,
    line: f32,
    hover: f32,
    tint: [f32; 4],
    vpn: f32,
    flow: f32,
    time: f32,
    speeds: VecDeque<f32>,
    sampled: Instant,
    top_speed: f32,
}

fn profile(y: f32) -> f32 {
    let a = y.abs();
    let s = if a < 0.55 {
        let t = a / 0.55;
        t * t * (3.0 - 2.0 * t)
    } else {
        (1.0 - ((a - 0.55) / 0.45).min(1.0).powi(3)).max(0.0).sqrt()
    };
    0.035 + 0.50 * s
}

/// Höhe der Sandoberfläche über der Engstelle, wenn `part` des Sandes in der oberen Hälfte liegt,
/// und in der unteren Hälfte, wenn `part` dort liegt. Gerechnet wird mit dem Volumen, nicht mit der Höhe.
fn levels(top: f32, bottom: f32) -> (f32, f32) {
    const N: usize = 200;
    const FULL: f32 = 0.80; // so viel vom Glas ist höchstens gefüllt
    let slice = |i: usize| profile((i as f32 + 0.5) / N as f32).powi(2);
    let all: f32 = (0..N).map(slice).sum();
    let rise = |want: f32, order: &mut dyn Iterator<Item = usize>| {
        let mut sum = 0.0;
        for (n, i) in order.enumerate() {
            let v = slice(i);
            if sum + v >= want {
                return (n as f32 + (want - sum) / v) / N as f32;
            }
            sum += v;
        }
        1.0
    };
    (rise(top.clamp(0.0, 1.0) * FULL * all, &mut (0..N)), -1.0 + rise(bottom.clamp(0.0, 1.0) * FULL * all, &mut (0..N).rev()))
}

/// Schwingt am Ende leicht über, wie ein echtes Glas, das man umdreht.
fn swing(t: f32) -> f32 {
    let t = t - 1.0;
    1.0 + 2.1 * t * t * t + 1.1 * t * t
}

impl Scene {
    pub fn new(state: &egui_wgpu::RenderState) -> Scene {
        let gpu = Gpu::new(&state.device, state.target_format);
        state.renderer.write().callback_resources.insert(gpu);
        Scene {
            mood: Mood::NoVpn, shown: None, part: 1.0, flip: 1.0, burst: 1.0, wave: 1.0, stream: 0.0, line: 0.0, hover: 0.0, tint: [1.0, 0.2, 0.2, 0.9], vpn: 0.0,
            flow: 0.0, time: 0.0, speeds: std::iter::repeat_n(0.0, SAMPLES + 1).collect(), sampled: Instant::now(), top_speed: 1e6,
        }
    }

    /// Neue Lage übernehmen und alle Bewegungen um `dt` Sekunden weiterdrehen.
    pub fn update(&mut self, dt: f32, shown: Option<[u8; 20]>, part: f32, mood: Mood, hover: bool) {
        let dt = dt.min(0.1);
        if shown != self.shown {
            let fresh = shown.is_some() && mood != Mood::Done;
            self.shown = shown;
            self.speeds.iter_mut().for_each(|v| *v = 0.0);
            self.part = if shown.is_some() { part } else { 1.0 };
            if fresh {
                self.flip = 0.0;
            }
        } else if mood == Mood::Done && matches!(self.mood, Mood::Loading(_)) {
            self.burst = 0.0;
        }
        if self.mood == Mood::NoVpn && mood != Mood::NoVpn {
            self.wave = 0.0;
        }
        self.mood = mood;
        let goal = if shown.is_some() { part } else { 1.0 };
        let ease = |v: &mut f32, to: f32, rate: f32| *v += (to - *v) * (1.0 - (-rate * dt).exp());
        ease(&mut self.part, goal, 3.0);
        self.flip = (self.flip + dt / 1.7).min(1.0);
        self.burst = (self.burst + dt / 2.4).min(1.0);
        self.wave = (self.wave + dt / 1.5).min(1.0);
        let speed = if let Mood::Loading(s) = mood { s as f32 } else { 0.0 };
        let runs = speed > 1000.0 && self.flip > 0.75;
        ease(&mut self.stream, if runs { 0.55 + 0.45 * (speed / 5e6).min(1.0) } else { 0.0 }, 4.0);
        ease(&mut self.line, if matches!(mood, Mood::Loading(_) | Mood::Paused | Mood::NoVpn) && shown.is_some() { 1.0 } else { 0.0 }, 2.0);
        ease(&mut self.hover, if hover { 1.0 } else { 0.0 }, 9.0);
        ease(&mut self.vpn, if mood == Mood::NoVpn { 0.0 } else { 1.0 }, 5.0);
        let tint = match mood {
            Mood::Idle | Mood::Loading(_) => [self.tint[0], self.tint[1], self.tint[2], 0.0],
            Mood::Paused => [0.62, 0.66, 0.80, 0.75],
            Mood::Done => [0.30, 1.0, 0.68, 0.62],
            Mood::NoVpn => [1.0, 0.22, 0.24, 0.88],
        };
        for (v, to) in self.tint.iter_mut().zip(tint) {
            ease(v, to, 3.5);
        }
        self.time = (self.time + dt) % 3600.0;
        self.flow = (self.flow + dt * self.stream * (0.8 + 0.9 * (speed / 8e6).min(1.0))) % 3600.0;
        let missed = (self.sampled.elapsed().as_secs_f32() / SAMPLE.as_secs_f32()) as usize;
        if missed > 0 {
            if matches!(mood, Mood::Loading(_)) {
                for _ in 0..missed.min(SAMPLES) {
                    self.speeds.pop_front();
                    self.speeds.push_back(speed);
                }
            }
            self.sampled += SAMPLE * missed as u32;
        }
        let top = self.speeds.iter().copied().fold(300_000.0, f32::max) * 1.1;
        ease(&mut self.top_speed, top, 2.0);
    }

    /// Steht alles still, muss auch nicht ständig neu gezeichnet werden.
    pub fn pause_between_frames(&self) -> Duration {
        let settling = self.flip < 1.0 || self.burst < 1.0 || self.wave < 1.0 || self.hover > 0.02 && self.hover < 0.98;
        Duration::from_millis(match self.mood {
            _ if settling => 16,
            Mood::Loading(_) => 22,
            Mood::Idle | Mood::Done => 40,
            Mood::Paused | Mood::NoVpn => 66,
        })
    }

    /// Durchschnitt der letzten Sekunden, damit die Restzeit nicht springt.
    pub fn calm_speed(&self) -> u64 {
        let last: Vec<f32> = self.speeds.iter().rev().take(20).copied().filter(|v| *v > 0.0).collect();
        (last.iter().sum::<f32>() / last.len().max(1) as f32) as u64
    }

    /// Zeichnet Hintergrund, den Lichtring der VPN-Anzeige in `ring` und, falls `glass` gesetzt ist, die Sanduhr (Mitte und halbe Höhe).
    pub fn paint_at(&self, p: &egui::Painter, at: egui::layers::ShapeIdx, rect: Rect, ring: Rect, glass: Option<(Pos2, f32)>) {
        // Kopfüber liegt der Sand auf der anderen Seite. Beim Drehen wechselt er in der Mitte der Bewegung.
        let turn = PI * (1.0 - swing(self.flip));
        let upside_down = turn.cos() < 0.0;
        let (turn, part) = if upside_down { (turn - PI, 1.0 - self.part) } else { (turn, self.part) };
        let (top, bottom) = levels(1.0 - part, part);
        let (c, half) = glass.unwrap_or((rect.center(), 0.0));
        let float = (self.time * 0.9).sin() * half * 0.012;
        let c = c - rect.min + egui::vec2(0.0, float);
        let once = |v: f32| if v < 1.0 { v } else { -1.0 };
        let still = if matches!(self.mood, Mood::Paused | Mood::NoVpn) { 1.0 } else { 0.0 };
        let mut u = [0.0; FLOATS];
        let r = ring.translate(-rect.min.to_vec2());
        u[..HEAD].copy_from_slice(&[
            rect.width(), rect.height(), self.time, self.flow,
            c.x, c.y, half * (1.0 + 0.025 * self.hover), turn,
            top, bottom, self.stream, self.hover,
            once(self.burst), once(self.wave), self.line, still,
            r.center().x, r.center().y, r.width() / 2.0, r.height() / 2.0,
            self.vpn, 0.0, 0.0, 0.0,
            self.tint[0], self.tint[1], self.tint[2], self.tint[3],
        ]);
        // Zwischen zwei Messungen weich verschieben und über Nachbarn mitteln, damit die Linie fließt.
        let slide = (self.sampled.elapsed().as_secs_f32() / SAMPLE.as_secs_f32()).clamp(0.0, 1.0);
        let mut v: Vec<f32> = (0..SAMPLES).map(|i| self.speeds[i] + (self.speeds[i + 1] - self.speeds[i]) * slide).collect();
        for _ in 0..3 {
            let w = v.clone();
            for i in 1..SAMPLES - 1 {
                v[i] = (w[i - 1] + 2.0 * w[i] + w[i + 1]) / 4.0;
            }
        }
        for (to, v) in u[HEAD..].iter_mut().zip(v) {
            *to = (v / self.top_speed).clamp(0.0, 1.0);
        }
        p.set(at, egui_wgpu::Callback::new_paint_callback(rect, Frame(u)));
    }

    pub fn accent(&self) -> Color32 {
        match self.mood {
            Mood::NoVpn => crate::ui::RED,
            Mood::Done => crate::ui::GREEN,
            _ => crate::ui::TEXT,
        }
    }
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl Gpu {
    fn new(dev: &wgpu::Device, format: wgpu::TextureFormat) -> Gpu {
        let shader = dev.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("Sanduhr"), source: wgpu::ShaderSource::Wgsl(include_str!("sanduhr.wgsl").into()) });
        let buffer = dev.create_buffer(&wgpu::BufferDescriptor { label: None, size: (FLOATS * 4) as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let pipeline = dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Sanduhr"),
            layout: None,
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(format.into())] }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let group = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
        });
        Gpu { pipeline, buffer, group }
    }
}

struct Frame([f32; FLOATS]);

impl CallbackTrait for Frame {
    fn prepare(&self, _: &wgpu::Device, queue: &wgpu::Queue, _: &ScreenDescriptor, _: &mut wgpu::CommandEncoder, res: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        if let Some(g) = res.get::<Gpu>() {
            let bytes: Vec<u8> = self.0.iter().flat_map(|v| v.to_ne_bytes()).collect();
            queue.write_buffer(&g.buffer, 0, &bytes);
        }
        vec![]
    }
    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, res: &CallbackResources) {
        if let Some(g) = res.get::<Gpu>() {
            pass.set_pipeline(&g.pipeline);
            pass.set_bind_group(0, &g.group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sand_moves_from_top_to_bottom() {
        let (t0, b0) = levels(1.0, 0.0);
        let (t1, b1) = levels(0.5, 0.5);
        let (t2, b2) = levels(0.0, 1.0);
        assert!(t0 > t1 && t1 > t2 && t2 < 0.01 && t0 < 0.95);
        assert!(b0 < b1 && b1 < b2 && b0 < -0.99 && b2 < -0.05);
        assert!(swing(0.0).abs() < 1e-5 && (swing(1.0) - 1.0).abs() < 1e-5);
    }
}
