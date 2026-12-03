use super::*;
use crate::chart::Hit;

// From One's TapNoteEffect, PureJudgeTap and LongNoteJudge particle systems.
const TAP_LIFE: f64 = 250.;
const PURE_LIFE: f64 = 500.;
const HOLD_LIFE: f64 = 490.;
const HOLD_INTERVAL: f64 = 100.;
// ArcArcManager.RenderArcs keeps the emitter enabled through endTiming + 115 ms.
const ARC_RELEASE: f64 = 115.;

impl Scene<'_> {
    pub(super) fn background_effects(&mut self, chart: &Chart, now: f64, darken: f64) {
        // The scenecontrol background canvas uses a 2048 by 1536 Shrink scaler.
        let scale = (self.w / 2048.).max(HEIGHT / 1536.);
        if darken > 0. {
            // bg_darken is a 1024-pixel sprite at the scenecontrol loader's 0.625 PPU.
            let size = 1024. / 0.625 * scale;
            self.img(
                "bg_darken",
                (self.w - size) * 0.5,
                (HEIGHT - size) * 0.5,
                size,
                size,
                tint([0, 0, 0, 255], darken as f32),
            );
        }
        // init positions and orders these two background sprites in the scene canvas.
        for (name, pixels, offset, alpha) in [
            (
                "arcahv-srt",
                [1281., 584.],
                271.,
                chart.controls.distortion.at(now),
            ),
            (
                "arcahv-debris",
                [1279., 496.],
                151.,
                chart.controls.debris.at(now),
            ),
        ] {
            if alpha > 0. {
                let [width, height] = pixels.map(|size| size * scale / 0.625);
                self.img(
                    name,
                    (self.w - width) * 0.5,
                    (HEIGHT - height) * 0.5 - offset * scale,
                    width,
                    height,
                    tint(WHITE, alpha as f32),
                );
            }
        }
        // CreateSprite uses 0.625 pixels per unit and redline sets scale (1500, 0.5).
        for height in chart.controls.redlines.at(now) {
            let w = 2400. * scale;
            let h = 35.2 * scale;
            self.img(
                "redline",
                (self.w - w) * 0.5,
                (HEIGHT - h) * 0.5 - height as f32 * scale,
                w,
                h,
                WHITE,
            );
        }
    }

    pub(super) fn connections(&mut self, ch: &Chart, now: f64) {
        if ch.links.is_empty() {
            return;
        }
        let far = ch
            .groups
            .iter()
            .map(|g| g.tap_far_time(now, self.reach))
            .fold(now, f64::max);
        let start = ch.links.partition_point(|c| (c.t as f64) < now);
        for c in ch.links[start..].iter().take_while(|c| c.t as f64 <= far) {
            if !ch.groups[c.floor_group].is_visible_at(now)
                || !ch.groups[c.sky_group].is_visible_at(now)
            {
                continue;
            }
            let depth = |group: usize, t: i32| {
                let g = &ch.groups[group];
                (g.pos(t as f64) - g.pos(now)) / self.reach
            };
            let floor_z = depth(c.floor_group, c.floor_t);
            let (sky_xy, sky_z) =
                ch.groups[c.sky_group].tap_position(c.sky, depth(c.sky_group, c.t));
            if (0.0..=1.0).contains(&floor_z) && (0.0..=1.0).contains(&sky_z) {
                let a = [(c.lane as f64 - 1.5) / 2., 0., floor_z];
                let b = [sky_xy[0], 1. + 4.5 * sky_xy[1], sky_z];
                let Some([floor, sky]) = self.connection_endpoints(a, b) else {
                    continue;
                };
                self.line(
                    floor.p,
                    sky.p,
                    0.1 * HEIGHT * 0.07 * floor.k,
                    0.1 * HEIGHT * 0.07 * sky.k,
                    tint(self.skin.connection_color, super::notes::far_alpha(floor_z)),
                );
            }
        }
    }

    fn connection_endpoints(&self, a: [f64; 3], b: [f64; 3]) -> Option<[Spot; 2]> {
        let project = |[x, h, z]: [f64; 3]| self.project(x, h, z);
        let mut endpoints = [project(a), project(b)];
        let [a_depth, b_depth] = endpoints.map(|p| p.depth);
        let near = 0.01;
        if a_depth < near && b_depth < near {
            return None;
        }
        if a_depth < near || b_depth < near {
            let t = f64::from((near - a_depth) / (b_depth - a_depth));
            let intersection = std::array::from_fn(|axis| a[axis] + t * (b[axis] - a[axis]));
            endpoints[usize::from(b_depth < near)] = project(intersection);
        }
        Some(endpoints)
    }

    pub(super) fn hits(&mut self, ch: &Chart, now: f64) {
        self.hold_particles(ch, now);
        let until = ch.hits.partition_point(|e| f64::from(e.t) <= now);
        for hit in ch.hits[..until]
            .iter()
            .rev()
            .take_while(|e| now - f64::from(e.t) < PURE_LIFE)
        {
            self.hit_effect(hit, now - f64::from(hit.t));
        }
    }

    fn animated_hit(&mut self, p: Spot, size: f32, phase: f32) {
        let atlas = self.skin.get("note_light");
        let [u, v, end_u, end_v] = atlas.uv;
        let width = (end_u - u) / 4.;
        let height = (end_v - v) / 4.;
        let at = |tile: u32| {
            [
                u + (tile % 4) as f32 * width,
                v + (tile / 4) as f32 * height,
            ]
        };
        let frame = (phase * 16.).clamp(0., 15.);
        let index = frame.floor() as u32;
        let [left, top] = at(index);
        let [next_u, next_v] = at((index + 1).min(15));
        let tile = Sprite {
            uv: [left, top, left + width, top + height],
            aspect: 1.,
        };

        let start = self.vertices.len();
        self.rect(
            p.p[0] - size / 2.,
            p.p[1] - size / 2.,
            size,
            size,
            tile,
            WHITE,
        );
        for vertex in &mut self.vertices[start..] {
            vertex.material = Material::TapJudge;
            vertex.uv_step = [next_u - left, next_v - top];
            vertex.blend = frame.fract();
        }
    }

    fn hold_particles(&mut self, chart: &Chart, now: f64) {
        for group in chart
            .groups
            .iter()
            .filter(|g| !g.noinput && g.is_visible_at(now))
        {
            for note in group.visible(now - ARC_RELEASE, now) {
                let spot = match &note.kind {
                    Kind::Hold(lane) if now < f64::from(note.end) => {
                        self.project((*lane as f64 - 1.5) / 2., 0., 0.)
                    }
                    Kind::Arc(arc)
                        if !arc.trace
                            && note.t < note.end
                            && now < f64::from(note.end) + ARC_RELEASE =>
                    {
                        let [x, y] = arc.point(note.phase(now));
                        self.sky(x, y, 0.)
                    }
                    _ => continue,
                };

                if spot.depth >= 0.01 {
                    self.hold_emitter(spot, note.t, now);
                }
            }
        }
    }

    fn hold_emitter(&mut self, spot: Spot, onset: i32, now: f64) {
        // LongNoteJudge prewarms one 50 ms loop. One stops and clears it on release.
        let elapsed = now - f64::from(onset) + 50.;
        let last = (elapsed / HOLD_INTERVAL).floor() as i64;
        let center = self.roll()(spot.p);

        for index in (last.saturating_sub(4).max(0)..=last).rev() {
            let age = ((elapsed - index as f64 * HOLD_INTERVAL) / HOLD_LIFE) as f32;
            if age >= 1. {
                continue;
            }

            // Deterministic seeds keep short clips and full renders on the same animation.
            let seed = (onset as u32).wrapping_add(index as u32);
            let random = seed.wrapping_mul(2_654_435_761) as f32 / u32::MAX as f32;
            let start_size = 3.3 + 0.4 * random;
            let size = start_size * (1. - 0.640625 * age) * HEIGHT * 0.07 * spot.k;
            let alpha = 0.5 + 0.5 * random;
            let color = [0.4, 0.2, 0.4]
                .map(|c| (255. * (c - 0.1 + 0.2 * random) * (1. - age * (1. - c))) as u8);

            let start = self.vertices.len();
            self.img(
                "particle_arc",
                center[0] - size / 2.,
                center[1] - size / 2.,
                size,
                size,
                [color[0], color[1], color[2], (255. * alpha) as u8],
            );
            for vertex in &mut self.vertices[start..] {
                vertex.material = Material::HoldJudge;
            }
        }
    }

    fn hit_effect(&mut self, hit: &Hit, age: f64) {
        let Hit {
            xy, sky, sustained, ..
        } = *hit;
        let p = if sky {
            self.sky(xy[0], xy[1], 0.)
        } else {
            self.project(xy[0], 0., 0.)
        };
        if p.depth < 0.01 {
            return;
        }
        let roll = self.roll();
        let tap_phase = (age / TAP_LIFE) as f32;
        if !sustained && !sky && age < TAP_LIFE {
            self.quad(
                [
                    self.ground(xy[0] - 0.24, 0.12),
                    self.ground(xy[0] + 0.24, 0.12),
                    [p.p[0] + 123., p.p[1]],
                    [p.p[0] - 123., p.p[1]],
                ]
                .map(&roll),
                self.skin.get("LaneHit"),
                tint([191, 160, 208, 52], 1. - tap_phase),
            );
        }
        let p = Spot { p: roll(p.p), ..p };
        if !sustained && age < TAP_LIFE {
            self.animated_hit(p, self.w * 0.35, tap_phase);
        }

        self.pure(p, age, sustained);
    }

    fn pure(&mut self, anchor: Spot, age: f64, sustained: bool) {
        let phase = (age / PURE_LIFE) as f32;
        let aspect = self.w / HEIGHT;
        let ratio = ((aspect - 4. / 3.) * 2.25).clamp(0., 1.);
        let reference_height = 1800. + (1080. - 1800.) * ratio;
        let initial_rise = 100. * HEIGHT / reference_height;
        // The effect camera has a 50° vertical FOV. PlayPureJudge spawns at depth 12.
        let pixels_per_unit = HEIGHT / (24. * 25_f32.to_radians().tan());
        let (rise, alpha) = if sustained {
            (
                2.7 * integrated_velocity(phase, &LONG_VELOCITY),
                1. - phase / 0.720592,
            )
        } else {
            (
                2.5 * integrated_velocity(phase, &TAP_VELOCITY),
                (1. - phase) / 0.75,
            )
        };
        let size = self.w * 0.08;
        self.img(
            "hit_pure",
            anchor.p[0] - size / 2.,
            anchor.p[1] - initial_rise - rise * pixels_per_unit - size / 2.,
            size,
            size,
            tint(WHITE, alpha),
        );
    }
}

// Serialized Unity velocity curves, with time, value and tangent at each key.
const TAP_VELOCITY: [(f32, f32, f32); 3] = [(0., 1., 0.), (0.285, 0.4, -2.3074), (0.65, 0., 0.)];
const LONG_VELOCITY: [(f32, f32, f32); 3] =
    [(0., 0.9, 0.), (0.305848, 0.329963, -1.4673), (1., 0., 0.)];

fn integrated_velocity(time: f32, keys: &[(f32, f32, f32)]) -> f32 {
    keys.windows(2)
        .map(|pair| {
            let (start, a, da) = pair[0];
            let (end, b, db) = pair[1];
            let length = end - start;
            let x = ((time - start) / length).clamp(0., 1.);
            let c2 = 3. * (b - a) - length * (2. * da + db);
            let c3 = 2. * (a - b) + length * (da + db);
            length * x * (a + x * (0.5 * length * da + x * (c2 / 3. + x * c3 / 4.)))
        })
        .sum()
}
