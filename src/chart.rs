mod camera;
mod index;
pub use camera::CameraPose;
mod parse;
mod scene;
pub use parse::parse;
use scene::SceneControls;
use std::f64::consts::FRAC_PI_2;

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub t: i32,
    pub bpm: f64,
    pub pos: f64,
}

#[derive(Clone, Copy, Debug)]
pub enum Ease {
    Linear,
    In,
    Out,
    Bezier,
}

impl Ease {
    fn eval(self, t: f64) -> f64 {
        match self {
            Self::Linear => t,
            Self::In => (t * FRAC_PI_2).sin(),
            Self::Out => 1. - (t * FRAC_PI_2).cos(),
            Self::Bezier => t * t * (3. - 2. * t),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ArcColor {
    Blue,
    Red,
    Green,
    Special,
}

#[derive(Debug)]
pub struct Arc {
    pub a: [f64; 2],
    pub b: [f64; 2],
    ease: [Ease; 2],
    pub color: ArcColor,
    pub trace: bool,
    pub designant: bool,
    pub tap_width: Option<f64>,
    pub smoothness: f64,
    pub head: bool,
    pub chain_start: i32,
    pub taps: Vec<i32>,
    pub fx: Option<String>,
}

impl Arc {
    pub fn point(&self, t: f64) -> [f64; 2] {
        std::array::from_fn(|i| {
            self.a[i] + (self.b[i] - self.a[i]) * self.ease[i].eval(t.clamp(0., 1.))
        })
    }
}

#[derive(Debug)]
pub enum Kind {
    Tap(u8),
    Hold(u8),
    Arc(Arc),
}

#[derive(Debug)]
pub struct Note {
    pub t: i32,
    pub end: i32,
    pub kind: Kind,
}

impl Note {
    pub fn phase(&self, t: f64) -> f64 {
        if self.t == self.end {
            0.
        } else {
            (t - self.t as f64) / (self.end as f64 - self.t as f64)
        }
    }
}

// Arcade-One build 170 has no flick renderer or judgement. Preserve these chart events for readers.
#[derive(Debug, PartialEq)]
#[allow(dead_code)]
pub struct Flick {
    pub time: i32,
    pub position: [f64; 2],
    pub direction: [f64; 2],
}

#[derive(Default)]
pub struct Group {
    pub noinput: bool,
    pub fading_holds: bool,
    pub trace_color: Option<[u8; 3]>,
    pub flicks: Vec<Flick>,
    pub extensions: Vec<String>,
    density: f64,
    pub tap_direction: Option<[f64; 3]>,
    pub timings: Vec<Timing>,
    pub notes: Vec<Note>,
    visibility: Vec<(i32, bool)>,
    ends: Vec<i32>,
    forward: bool,
}

impl Group {
    pub fn tap_position(&self, [x, y]: [f64; 2], z: f64) -> ([f64; 2], f64) {
        let Some([dx, dy, dz]) = self.tap_direction else {
            return ([x, y], z);
        };
        ([x + 100. * z * dx / 8.5, y + 100. * z * dy / 4.5], z * dz)
    }

    pub fn tap_far_time(&self, now: f64, reach: f64) -> f64 {
        match self.tap_direction {
            None => self.far_time(now, reach),
            Some([_, _, dz]) if dz > 0. => self.far_time(now, reach / dz.min(1.)),
            Some(_) => f64::INFINITY,
        }
    }

    pub fn is_visible_at(&self, time: f64) -> bool {
        let applied = self
            .visibility
            .partition_point(|&(t, _)| f64::from(t) <= time);
        self.visibility[..applied]
            .last()
            .is_none_or(|&(_, visible)| visible)
    }

    pub fn timing(&self, t: f64) -> Timing {
        self.timings[self
            .timings
            .partition_point(|p| p.t as f64 <= t)
            .saturating_sub(1)]
    }

    // Units are quarter notes. Integrating each timing section preserves continuity at BPM changes.
    pub fn pos(&self, t: f64) -> f64 {
        let p = self.timing(t);
        p.pos + (t - p.t as f64) * p.bpm / 60000.
    }

    pub fn far_time(&self, now: f64, reach: f64) -> f64 {
        if !self.forward {
            return f64::INFINITY;
        }
        // Round the inclusive edge outward so an exact redline or note cannot
        // disappear due to the position-to-time round trip.
        let pos = (self.pos(now) + reach).next_up();
        let p = self.timings[self
            .timings
            .partition_point(|p| p.pos <= pos)
            .saturating_sub(1)];
        if p.bpm == 0. {
            return f64::INFINITY;
        }
        (p.t as f64 + (pos - p.pos) * 60000. / p.bpm).next_up()
    }

    pub fn visible(&self, now: f64, far: f64) -> &[Note] {
        let start = self.ends.partition_point(|&e| (e as f64) < now - 1.);
        let rest = &self.notes[start..];
        &rest[..rest.partition_point(|n| n.t as f64 <= far)]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Sound {
    Tap,
    Arc,
    Custom(String),
}

pub struct Connection {
    pub t: i32,
    pub lane: u8,
    pub floor_group: usize,
    pub floor_t: i32,
    pub sky: [f64; 2],
    pub sky_group: usize,
}

#[derive(Clone, Copy)]
pub struct Hit {
    pub t: i32,
    pub xy: [f64; 2],
    pub sky: bool,
    pub sustained: bool,
}

pub struct Chart {
    pub metadata: Vec<(String, String)>,
    pub warnings: Vec<(usize, String)>,
    pub controls: SceneControls,
    pub links: Vec<Connection>,
    pub offset: i32,
    pub groups: Vec<Group>,
    pub ticks: Vec<i32>,
    pub sounds: Vec<(i32, Sound)>,
    pub hits: Vec<Hit>,
    pub base: f64,
}
