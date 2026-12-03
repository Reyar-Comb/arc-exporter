use anyhow::{Result, bail};

#[derive(Clone, Copy)]
pub(super) enum CameraEase {
    Linear,
    In,
    Out,
    Reset,
}

impl CameraEase {
    pub(super) fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "s" | "l" => Self::Linear,
            "qi" => Self::In,
            "qo" => Self::Out,
            "reset" => Self::Reset,
            _ => bail!("unknown camera easing {value}"),
        })
    }

    fn sample(self, phase: f32) -> f32 {
        match self {
            Self::In => phase.powi(3),
            Self::Out => 1. - (1. - phase).powi(3),
            Self::Linear | Self::Reset => phase,
        }
    }
}

pub(super) struct CameraEvent {
    pub start: i32,
    pub duration: i32,
    pub ease: CameraEase,
    pub movement: [f32; 3],
    pub rotation: [f32; 3],
}

#[derive(Default, Clone, Copy)]
pub struct CameraPose {
    pub movement: [f32; 3],
    pub rotation: [f32; 3],
    pub automatic_tilt: bool,
}

#[derive(Default)]
pub struct CameraTrack(pub(super) Vec<CameraEvent>);

impl CameraTrack {
    pub fn at(&self, time: f64) -> Option<CameraPose> {
        let count = self
            .0
            .partition_point(|event| f64::from(event.start) <= time);
        let active = &self.0[..count];
        let last = active.last()?;
        let mut pose = CameraPose {
            automatic_tilt: matches!(last.ease, CameraEase::Reset),
            ..Default::default()
        };
        let first = active
            .iter()
            .rposition(|e| matches!(e.ease, CameraEase::Reset))
            .unwrap_or(0);
        for event in &active[first..] {
            let elapsed = time - f64::from(event.start);
            let phase = if elapsed <= 0. {
                0.
            } else if event.duration == 0 {
                1.
            } else {
                (elapsed / f64::from(event.duration)).min(1.) as f32
            };
            let amount = event.ease.sample(phase);
            for axis in 0..3 {
                pose.movement[axis] += event.movement[axis] * amount;
                pose.rotation[axis] += event.rotation[axis] * amount;
            }
        }
        Some(pose)
    }
}
