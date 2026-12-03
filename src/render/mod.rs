mod arc_mesh;
mod arcs;
mod camera;
mod gauge;
mod hud;
mod notes;
mod opening;
mod overlay;
mod track;

use crate::{
    chart::{Arc, Chart, Group, Kind, Note},
    skin::{Skin, Sprite},
    video::{Material, Vertex},
};
use arc_mesh::ArcSampling;
use camera::Camera;

type Pt = [f32; 2];
type Color = [u8; 4];
const WHITE: Color = [255; 4];
const HEIGHT: f32 = 900.;

fn tint(c: Color, v: f32) -> Color {
    [c[0], c[1], c[2], (c[3] as f32 * v.clamp(0., 1.)) as u8]
}

#[derive(Clone, Copy)]
struct Spot {
    p: Pt,
    k: f32,
    depth: f32,
}

pub struct Scene<'a> {
    pub vertices: Vec<Vertex>,
    skin: &'a Skin,
    w: f32,
    reach: f64,
    base_bpm: f64,
    drop_rate: f64,
    overflow_gauge: bool,
    arc_sampling: ArcSampling,
    camera: Camera,
    sky_items: Vec<arcs::SkyItem>,
    tilt: f32,
    previous_ms: Option<f64>,
}

impl<'a> Scene<'a> {
    pub fn new(
        skin: &'a Skin,
        aspect: f32,
        base_bpm: f64,
        speed: f64,
        preferences: &serde_json::Value,
    ) -> Self {
        Self {
            vertices: Vec::with_capacity(10000),
            skin,
            w: aspect * HEIGHT,
            reach: 100000. * base_bpm / (30. * speed * 60000.),
            base_bpm,
            drop_rate: 30. * speed,
            overflow_gauge: preferences["HpBarChange"].as_i64().unwrap_or(1) == 1,
            arc_sampling: ArcSampling::new(preferences),
            camera: Camera::new(aspect),
            sky_items: Vec::with_capacity(128),
            tilt: 0.,
            previous_ms: None,
        }
    }

    fn quad(&mut self, q: [Pt; 4], s: Sprite, c: Color) {
        self.quad_colors(q, s, [c; 4]);
    }

    fn quad_colors(&mut self, q: [Pt; 4], s: Sprite, colors: [Color; 4]) {
        let [u, v, uu, vv] = s.uv;
        let uv = [[u, v], [uu, v], [uu, vv], [u, vv]];
        self.vertices.extend([0, 1, 2, 0, 2, 3].map(|i| Vertex {
            xy: q[i],
            uv: uv[i],
            color: colors[i],
            material: Material::Sprite,
            depth: 1.,
            uv_step: [0.; 2],
            blend: 0.,
        }));
    }

    // Normalized chart x and scroll depth, with height in Unity world units.
    fn world_vertex(&self, [x, h, z]: [f64; 3], uv: Pt, color: Color) -> Vertex {
        let spot = self.project(x, h, z);
        Vertex {
            xy: spot.p,
            uv,
            color,
            material: Material::Sprite,
            depth: spot.depth,
            uv_step: [0.; 2],
            blend: 0.,
        }
    }

    fn world_quad(&mut self, corners: [[f64; 3]; 4], sprite: Sprite, colors: [Color; 4]) {
        let [u, v, uu, vv] = sprite.uv;
        let uv = [[u, v], [uu, v], [uu, vv], [u, vv]];
        let verts = [0, 1, 2, 3].map(|i| self.world_vertex(corners[i], uv[i], colors[i]));
        self.vertices.extend([0, 1, 2, 0, 2, 3].map(|i| verts[i]));
    }

    fn flat(&mut self, q: [Pt; 4], c: Color) {
        self.quad(q, self.skin.get("white"), c)
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, s: Sprite, c: Color) {
        self.quad([[x, y], [x + w, y], [x + w, y + h], [x, y + h]], s, c);
    }

    fn img(&mut self, k: &str, x: f32, y: f32, w: f32, h: f32, c: Color) {
        self.rect(x, y, w, h, self.skin.get(k), c)
    }

    fn line(&mut self, a: Pt, b: Pt, wa: f32, wb: f32, c: Color) {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if len < 0.01 {
            return;
        }
        let (x, y) = (-dy / len * 0.5, dx / len * 0.5);
        self.flat(
            [
                [a[0] + x * wa, a[1] + y * wa],
                [b[0] + x * wb, b[1] + y * wb],
                [b[0] - x * wb, b[1] - y * wb],
                [a[0] - x * wa, a[1] - y * wa],
            ],
            c,
        );
    }

    // AFF x=0/1 are half a lane in from the centres of the two outside lanes.
    fn project(&self, x: f64, height: f64, z: f64) -> Spot {
        self.camera.project(self.w, x, height, z)
    }

    fn ground(&self, x: f64, z: f64) -> Pt {
        self.project(x, 0., z).p
    }

    fn sky(&self, x: f64, y: f64, z: f64) -> Spot {
        self.project(x, 1. + 4.5 * y, z)
    }

    fn background(&mut self) {
        let bg = self.skin.get("base_light");
        let bh = (self.w / bg.aspect).max(HEIGHT);
        let bw = bh * bg.aspect;
        self.rect((self.w - bw) / 2., (HEIGHT - bh) / 2., bw, bh, bg, WHITE);
    }

    fn sky_input(&mut self) {
        // Both sprites lie in the vertical SkyInput plane at the judgement line.
        let ratio = ((f64::from(self.w / HEIGHT) - 4. / 3.) * 2.25).clamp(0., 1.);
        let label_x = 0.5 + (6.5 + 0.6 * ratio) / 8.5;
        let sky_height = 5.5 + 2.745 * self.camera.widen;
        for (name, x, h, width, height) in [
            (
                "SkyInputLine",
                0.5,
                sky_height,
                19.2 + 20. * self.camera.widen,
                0.51,
            ),
            ("SkyInputLabel", label_x, sky_height + 0.1, 1.3, 0.39),
        ] {
            let dx = width / (2. * 8.5);
            let dy = height * 0.5;
            self.world_quad(
                [
                    [x - dx, h + dy, 0.],
                    [x + dx, h + dy, 0.],
                    [x + dx, h - dy, 0.],
                    [x - dx, h - dy, 0.],
                ],
                self.skin.get(name),
                [WHITE; 4],
            );
        }
    }

    pub fn draw(&mut self, ch: &Chart, now: f64, progress: f64) {
        self.vertices.clear();
        self.background();
        let (alpha, darken) = ch.controls.display.at(now);
        self.background_effects(ch, now, darken);
        let first = self.vertices.len();
        // Six texture cycles per second at drop rate 150 and base BPM.
        let phase = (4. * ch.groups[0].pos(now) / self.reach).rem_euclid(1.);
        self.camera.widen = ch.controls.camera.at(now);
        self.update_tilt(ch, now);
        let lanes = ch.controls.lanes.at(now);
        self.runway(phase, lanes, alpha);
        self.floor_notes(ch, now);
        self.collect_sky(ch, now);
        self.connections(ch, now);
        self.paint_sky();
        self.sky_input();
        self.roll_playfield(first);
        // ComboCanvas sits at depth 90, behind the judge billboards at depth 12.
        let combo = ch.ticks.partition_point(|&t| f64::from(t) <= now);
        self.combo(combo);
        self.hits(ch, now);
        self.hud(ch, combo, now, progress);
    }
}
