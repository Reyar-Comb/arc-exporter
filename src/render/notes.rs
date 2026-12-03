use super::*;

#[derive(Clone, Copy)]
pub(super) struct Window<'a> {
    pub group: &'a Group,
    pub now: f64,
    origin: f64,
    reach: f64,
    pub far: f64,
    length_bias: f64,
}

impl<'a> Window<'a> {
    pub fn new(group: &'a Group, now: f64, scene: &Scene<'_>) -> Self {
        let speed = (group.timing(now).bpm / scene.base_bpm).clamp(0.001, 5.);
        Self {
            group,
            now,
            origin: group.pos(now),
            reach: scene.reach,
            far: group.tap_far_time(now, scene.reach),
            length_bias: scene.drop_rate / 195. + 0.5 * speed,
        }
    }

    pub fn depth(self, t: f64) -> f64 {
        (self.group.pos(t) - self.origin) / self.reach
    }

    pub fn note_length(self, z: f64) -> f64 {
        2. + self.length_bias + z.max(0.) * (5.1 + self.length_bias * 0.5)
    }

    pub fn notes(self) -> impl Iterator<Item = &'a Note> {
        self.group
            .visible(self.now, self.far)
            .iter()
            .rev()
            .filter(move |n| f64::from(n.end) >= self.now)
    }
}

pub(super) fn far_alpha(z: f64) -> f32 {
    ((1. - z) * 10.).clamp(0., 1.) as f32
}

impl Scene<'_> {
    pub(super) fn floor_notes(&mut self, ch: &Chart, now: f64) {
        for group in ch.groups.iter().filter(|g| g.is_visible_at(now)) {
            let window = Window::new(group, now, self);
            for note in window.notes() {
                match note.kind {
                    Kind::Tap(lane) => self.tap(lane, window.depth(note.t.into()), window),
                    Kind::Hold(lane) => self.hold(note, lane, window),
                    Kind::Arc(_) => (),
                }
            }
        }
    }

    fn floor_sprite(&mut self, lane: u8, near: f64, far: f64, sprite: Sprite, color: Color) {
        let x = (f64::from(lane) - 1.5) / 2.;
        let half = 2.47 * 1.53 / (2. * 8.5);
        self.world_quad(
            [
                [x - half, 0., far],
                [x + half, 0., far],
                [x + half, 0., near],
                [x - half, 0., near],
            ],
            sprite,
            [color; 4],
        );
    }

    fn tap(&mut self, lane: u8, z: f64, window: Window<'_>) {
        if !(0. ..=1.).contains(&z) {
            return;
        }
        let tail = z + 0.64 * window.note_length(z) / 100.;
        self.floor_sprite(
            lane,
            z,
            tail,
            self.skin.get("TapNote"),
            tint(WHITE, far_alpha(z)),
        );
    }

    fn hold(&mut self, note: &Note, lane: u8, window: Window<'_>) {
        let active = window.now >= f64::from(note.t);
        let judging = active && !window.group.noinput;
        let head = if judging {
            0.
        } else {
            window.depth(note.t.into())
        };
        let tail = window.depth(note.end.into());
        let (from, to) = (head.min(tail), head.max(tail));

        // HoldNote clips its original sprite UV at the runway horizon.
        let start = from.max(0.);
        let end = to.min(1.0125);
        if start >= end || from > 1. {
            return;
        }

        let mut sprite = self.skin.get(if judging {
            "HoldNoteHighlight"
        } else {
            "HoldNote"
        });
        let [_, top, _, bottom] = sprite.uv;
        let v = |z| bottom + (top - bottom) * ((z - from) / (to - from)) as f32;
        sprite.uv[1] = v(end);
        sprite.uv[3] = v(start);

        let alpha = if active && window.group.noinput {
            window.group.unjudged_hold_alpha(note, window.now)
        } else {
            1.
        };
        self.floor_sprite(lane, start, end, sprite, tint(WHITE, alpha * 220. / 255.));
    }

    pub(super) fn sky_tap(
        &mut self,
        [x, y]: [f64; 2],
        z: f64,
        length: f64,
        style: super::arcs::TapStyle,
        shadow: bool,
    ) {
        let height = 1. + 4.5 * y;
        let half = 4.25 * style.width / (2. * 8.5);
        let edge = |h, z| [[x - half, h, z], [x + half, h, z]];
        let alpha = ((1. - z) * 5.).clamp(0., 1.) as f32;

        if shadow {
            let back = z + 0.012 * (length + (height / 12.).clamp(0., 5. / 12.));
            let [a, b] = edge(0., back);
            let [c, d] = edge(0., z);
            self.world_quad(
                [a, b, d, c],
                self.skin.get("ArcTapShadow"),
                [tint([125, 125, 125, 128], alpha); 4],
            );
            return;
        }

        let back = z + 0.012 * length;
        let [a, b] = edge(height + 0.3, back);
        let [c, d] = edge(height + 0.3, z);
        let [e, f] = edge(height - 0.3, z);
        let [g, h] = edge(height - 0.3, back);
        let sprite = self.skin.get("tap_l");
        let colors = [tint(style.color, alpha.min(0.96)); 4];

        // The built-in cube uses independent UVs for each face.
        if x - half > self.camera.chart_x() {
            self.world_quad([g, e, c, a], sprite, colors);
        } else if x + half < self.camera.chart_x() {
            self.world_quad([f, h, b, d], sprite, colors);
        }
        if height + 0.3 < f64::from(self.camera.height()) {
            self.world_quad([a, b, d, c], sprite, colors);
        } else if height - 0.3 > f64::from(self.camera.height()) {
            self.world_quad([e, f, h, g], sprite, colors);
        }
        self.world_quad([f, e, c, d], sprite, colors);
    }
}
