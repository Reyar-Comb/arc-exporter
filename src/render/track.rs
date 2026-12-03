use super::*;

// The track prefab is rotated onto the floor and stretched on its local X axis.
const TRACK_SCALE: f64 = 1.78965;
const LANE_UNIT: f64 = 8.5;
const EDGE_U: f64 = 36. / 1024.;

fn floor_rect(x: [f64; 2], far: f64, near: f64, height: f64) -> [[f64; 3]; 4] {
    let [l, r] = x;
    [
        [l, height, far],
        [r, height, far],
        [r, height, near],
        [l, height, near],
    ]
}

impl Scene<'_> {
    pub(super) fn runway(&mut self, phase: f64, lanes: f64, alpha: f64) {
        let first = self.vertices.len();
        if lanes > 0. {
            self.extra_floor(lanes);
        }

        // One's Base/Side and Extra share the moving track texture.
        if lanes == 0. {
            self.track_strip([0., 1.], 0., phase, 1.);
        } else {
            self.track_strip([EDGE_U, 1. - EDGE_U], 0., phase, 1.);
            let shift = (7.25 - 4.94) * TRACK_SCALE / LANE_UNIT;
            for (uv, displacement) in [([0., EDGE_U], -shift), ([1. - EDGE_U, 1.], shift)] {
                self.track_strip(uv, 0., phase, 1. - lanes);
                self.track_strip(uv, displacement, phase, lanes);
            }
        }

        for x in [0., 0.5, 1.] {
            self.divider(x, 1.);
        }
        if lanes > 0. {
            for x in [-0.5, 1.5] {
                self.divider(x, lanes);
            }
        }
        if alpha < 1. {
            for vertex in &mut self.vertices[first..] {
                vertex.color = tint(vertex.color, alpha as f32);
            }
        }

        if lanes > 0. {
            self.critical_line("track_critical_extra_dark", 14.15 * TRACK_SCALE, 0., lanes);
        }
        self.critical_line("track_critical_line", 17., 0.020008, 1.);
    }

    fn track_strip(&mut self, [left, right]: [f64; 2], shift: f64, phase: f64, alpha: f64) {
        if alpha == 0. {
            return;
        }
        let near = self.camera.near_ground();
        let width = 10.24 * TRACK_SCALE / LANE_UNIT;
        let vertices = [(left, 1.), (right, 1.), (right, near), (left, near)].map(|(u, z)| {
            let x = 0.5 + (u - 0.5) * width + shift;
            let spot = self.project(x, 0., z);
            Vertex {
                xy: spot.p,
                uv: [u as f32, (-(53.5 + 100. * z) / 2.56 - phase) as f32],
                color: tint(WHITE, alpha as f32),
                material: Material::Runway,
                depth: spot.depth,
                uv_step: [0.; 2],
                blend: 0.,
            }
        });
        self.vertices
            .extend([0, 1, 2, 0, 2, 3].map(|i| vertices[i]));
    }

    fn extra_floor(&mut self, lanes: f64) {
        // Extra/Track moves 120 local units along the runway as it fades in.
        let far = 1. - 1.2 * (1. - lanes);
        let near = self.camera.near_ground();
        if far <= near {
            return;
        }
        let half = 14.28 * TRACK_SCALE / (2. * LANE_UNIT);
        let mut sprite = self.skin.get("track_extralane_light");
        let [_, top, _, bottom] = sprite.uv;
        sprite.uv[3] = top + (bottom - top) * ((far - near) / 1.535) as f32;
        self.world_quad(
            floor_rect([0.5 - half, 0.5 + half], far, near, 0.),
            sprite,
            [tint(WHITE, lanes as f32); 4],
        );
    }

    fn divider(&mut self, x: f64, alpha: f64) {
        let mut sprite = self.skin.get("track_lane_divider");
        let half = 0.12 / (2. * LANE_UNIT);
        let x = [x - half, x + half];
        let pivot = -0.03;
        let length = 7.96 * 12.4372 / 100.;
        let colors = [tint(WHITE, alpha as f32); 4];
        self.world_quad(floor_rect(x, pivot + length, pivot, 0.), sprite, colors);

        // DividersReverse shares the pivot, with its UV running back towards the viewer.
        let near = self.camera.near_ground();
        let [_, top, _, bottom] = sprite.uv;
        sprite.uv[1] = bottom;
        sprite.uv[3] = bottom + (top - bottom) * ((pivot - near) / length) as f32;
        self.world_quad(floor_rect(x, pivot, near, 0.), sprite, colors);
    }

    fn critical_line(&mut self, key: &str, width: f64, height: f64, alpha: f64) {
        let half = width / (2. * LANE_UNIT);
        self.world_quad(
            floor_rect([0.5 - half, 0.5 + half], -0.005, 0.005, height),
            self.skin.get(key),
            [tint(WHITE, alpha as f32); 4],
        );
    }
}
