use anyhow::{Result, ensure};

#[derive(Default)]
pub struct SceneControls {
    pub redlines: RedLines,
    pub debris: SpriteOpacity,
    pub distortion: SpriteOpacity,
    pub display: TrackDisplay,
    pub lanes: TransitionTrack,
    pub camera: TransitionTrack,
    pub movement: super::camera::CameraTrack,
}

impl SceneControls {
    pub(super) fn sort(&mut self) {
        self.movement.0.sort_by_key(|e| e.start);
        self.redlines.prepare();
        self.debris.prepare();
        self.distortion.prepare();
        self.display.prepare();
        self.lanes.0.sort_by_key(|e| e.start);
        self.camera.0.sort_by_key(|e| e.start);
    }
}

struct Transition {
    start: i32,
    duration: f64,
    enabled: bool,
}

#[derive(Default)]
pub struct TransitionTrack(Vec<Transition>);

impl TransitionTrack {
    pub(super) fn push(&mut self, start: i32, duration: f64, enabled: bool) -> Result<()> {
        ensure!(duration >= 0., "negative scene transition duration");
        self.0.push(Transition {
            start,
            duration,
            enabled,
        });
        Ok(())
    }

    pub fn at(&self, now: f64) -> f64 {
        let count = self
            .0
            .partition_point(|event| f64::from(event.start) <= now);
        let Some(event) = self.0[..count].last() else {
            return 0.;
        };
        let phase = if event.duration == 0. {
            1.
        } else {
            ((now - f64::from(event.start)) / event.duration).min(1.)
        };
        if event.enabled { phase } else { 1. - phase }
    }
}

#[derive(Default)]
pub struct SpriteOpacity(Vec<AlphaKey>);

struct AlphaKey {
    time: i32,
    duration: f64,
    from: f64,
    to: f64,
}

impl AlphaKey {
    fn at(&self, now: f64) -> f64 {
        let phase = if self.duration == 0. {
            1.
        } else {
            ((now - f64::from(self.time)) / self.duration).clamp(0., 1.)
        };
        self.from + phase * (self.to - self.from)
    }
}

impl SpriteOpacity {
    pub(super) fn fade(&mut self, time: i32, seconds: f64, alpha: i32) -> Result<()> {
        ensure!(
            seconds >= 0. && (0..=255).contains(&alpha),
            "invalid sprite fade"
        );
        self.0.push(AlphaKey {
            time,
            duration: seconds * 1000.,
            from: 0.,
            to: f64::from(alpha) / 255.,
        });
        Ok(())
    }

    fn prepare(&mut self) {
        self.0.sort_by_key(|e| e.time);
        for i in 1..self.0.len() {
            self.0[i].from = self.0[i - 1].at(f64::from(self.0[i].time));
        }
    }

    pub fn at(&self, now: f64) -> f64 {
        let count = self.0.partition_point(|e| f64::from(e.time) <= now);
        self.0[..count].last().map_or(0., |e| e.at(now))
    }
}

struct RedLine {
    start: i32,
    end: f64,
    height: f64,
    latest_end: f64,
}

#[derive(Default)]
pub struct RedLines(Vec<RedLine>);

impl RedLines {
    pub(super) fn push(&mut self, start: i32, seconds: f64) -> Result<()> {
        let end = f64::from(start) + (seconds * 1000.).trunc();
        ensure!(end.is_finite() && seconds >= 0., "invalid redline duration");
        // One chooses a random pixel row for each instance, including simultaneous lines.
        // Use a stable seed so seeking and linear playback give identical positions.
        let mut seed = (start as u32) ^ (self.0.len() as u32).wrapping_mul(0x9e3779b9);
        seed ^= seed >> 16;
        seed = seed.wrapping_mul(0x85ebca6b);
        seed ^= seed >> 13;
        let height = f64::from(((seed % 8600) as i32 - 4300) / 10);
        self.0.push(RedLine {
            start,
            end,
            height,
            latest_end: end,
        });
        Ok(())
    }

    fn prepare(&mut self) {
        self.0.sort_by_key(|line| line.start);
        let mut latest = f64::NEG_INFINITY;
        for line in &mut self.0 {
            latest = latest.max(line.end);
            line.latest_end = latest;
        }
    }

    pub fn at(&self, now: f64) -> impl Iterator<Item = f64> + '_ {
        let first = self.0.partition_point(|line| line.latest_end <= now);
        self.0[first..]
            .iter()
            .take_while(move |line| f64::from(line.start) <= now)
            .filter(move |line| now < line.end)
            .map(|line| line.height)
    }
}

struct Fade {
    start: i32,
    duration: f64,
    target: f64,
    from_alpha: f64,
    from_darken: f64,
}

impl Fade {
    fn sample(&self, now: f64) -> (f64, f64) {
        let elapsed = now - f64::from(self.start);
        let interpolate = |from: f64, to: f64, duration: f64| {
            let ratio = if duration == 0. {
                1.
            } else {
                (elapsed / duration).clamp(0., 1.)
            };
            from + (to - from) * ratio
        };
        let darken = if self.target < 1. { 1. } else { 0. };
        (
            interpolate(self.from_alpha, self.target, self.duration),
            interpolate(self.from_darken, darken, 250.),
        )
    }
}

#[derive(Default)]
pub struct TrackDisplay(Vec<Fade>);

impl TrackDisplay {
    pub(super) fn push(&mut self, start: i32, duration: f64, target: f64) -> Result<()> {
        ensure!(
            duration.is_finite() && duration >= 0.,
            "invalid track fade duration"
        );
        self.0.push(Fade {
            start,
            duration,
            target,
            from_alpha: 1.,
            from_darken: 0.,
        });
        Ok(())
    }

    fn prepare(&mut self) {
        self.0.sort_by_key(|e| e.start);
        for i in 1..self.0.len() {
            let (alpha, darken) = self.0[i - 1].sample(f64::from(self.0[i].start));
            self.0[i].from_alpha = alpha;
            self.0[i].from_darken = darken;
        }
    }

    pub fn at(&self, now: f64) -> (f64, f64) {
        let count = self.0.partition_point(|fade| f64::from(fade.start) <= now);
        self.0[..count]
            .last()
            .map_or((1., 0.), |fade| fade.sample(now))
    }
}
