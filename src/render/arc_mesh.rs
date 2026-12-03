use super::{Arc, Color, Note};

pub(super) struct ArcSampling {
    density: f64,
    legacy: bool,
}

impl ArcSampling {
    pub fn new(prefs: &serde_json::Value) -> Self {
        Self {
            density: prefs["ArcNum"].as_f64().unwrap_or(7000.) / 1000.,
            legacy: prefs["Legacy"].as_bool().unwrap_or(true),
        }
    }

    pub fn step(&self, note: &Note, arc: &Arc) -> f64 {
        let duration = f64::from(note.end) - f64::from(note.t);
        let factor = if self.legacy {
            if duration < 1000. { 2. } else { 1. }
        } else {
            2. * (arc.b[0] - arc.a[0]).hypot(arc.b[1] - arc.a[1])
        };

        let segments_per_second = (self.density * factor).floor();
        if segments_per_second < 1. {
            return duration.max(1.);
        }
        // Bound work even for multi-day arcs in stopped or reversing timing groups.
        (1000. / (segments_per_second * arc.smoothness))
            .floor()
            .max(1.)
            .max((duration / 65536.).ceil())
    }

    pub fn intervals(
        note: &Note,
        start: f64,
        end: f64,
        step: f64,
    ) -> impl DoubleEndedIterator<Item = (f64, f64)> {
        let origin = f64::from(note.t);
        let last = f64::from(note.end);
        let first = ((start - origin) / step).floor() as usize;
        let count = ((end - origin) / step).ceil() as usize;
        (first..count.max(first + 1)).map(move |i| {
            let t = origin + i as f64 * step;
            (t.min(last), (t + step).min(last))
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct ArcPoint {
    pub xy: [f64; 2],
    pub z: f64,
    pub v: f64,
}

impl ArcPoint {
    pub fn new((xy, z): ([f64; 2], f64)) -> Self {
        Self { xy, z, v: 0. }
    }

    fn towards(self, to: Self, t: f64) -> Self {
        let mix = |a, b| a + (b - a) * t.clamp(0., 1.);
        Self {
            xy: [mix(self.xy[0], to.xy[0]), mix(self.xy[1], to.xy[1])],
            z: mix(self.z, to.z),
            v: mix(self.v, to.v),
        }
    }
}

pub(super) struct ArcSpan {
    pub start: ArcPoint,
    pub end: ArcPoint,
}

impl ArcSpan {
    pub fn new(start: ArcPoint, end: ArcPoint) -> Self {
        Self {
            start,
            end: ArcPoint { v: 1., ..end },
        }
    }

    pub fn slice(&self, from: f64, to: f64) -> Self {
        Self {
            start: self.start.towards(self.end, from),
            end: self.start.towards(self.end, to),
        }
    }

    pub fn visible(self) -> Option<Self> {
        let (a, b) = (self.start.z, self.end.z);
        if a.min(b) > 1. || a.max(b) < 0. {
            return None;
        }
        if (0. ..=1.).contains(&a) && (0. ..=1.).contains(&b) {
            return Some(self);
        }
        let near = -a / (b - a);
        let far = (1. - a) / (b - a);
        Some(self.slice(near.min(far), near.max(far)))
    }
}

pub(super) fn arc_color(color: crate::chart::ArcColor, height: f64) -> Color {
    use crate::chart::ArcColor;
    // ArcArcRenderer prefab high/low colors; Arcade/Arc interpolates by world height.
    let (low, high) = match color {
        ArcColor::Blue => ([25., 159., 234.], [12., 212., 212.]),
        ArcColor::Red => ([239., 105., 154.], [255., 150., 220.]),
        ArcColor::Green => ([40., 199., 30.], [35., 255., 108.]),
        // Wide taps and traces supply their own materials.
        ArcColor::Special => return [0; 4],
    };

    let [r, g, b] = std::array::from_fn(|i| {
        (low[i] + (high[i] - low[i]) * height.clamp(-0.2, 1.)).round() as u8
    });
    [r, g, b, 191]
}

// A section of the open roof, ordered left eave, ridge, right eave.
impl ArcPoint {
    pub fn section(self, radius: f64) -> [[f64; 3]; 3] {
        let [x, y] = self.xy;
        let h = 1. + 4.5 * y;
        [
            [x - radius / 8.5, h - radius * 0.5, self.z],
            [x, h + radius * 0.5, self.z],
            [x + radius / 8.5, h - radius * 0.5, self.z],
        ]
    }

    pub fn head(self, radius: f64, direction: f64) -> [[f64; 3]; 4] {
        let [left, ridge, right] = self.section(radius);
        let tip = [ridge[0], left[1], self.z - direction * radius / 200.];
        [ridge, left, tip, right]
    }
}

pub(super) const HEAD_TRIANGLES: [usize; 6] = [0, 2, 1, 0, 3, 2];
