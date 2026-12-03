use super::*;

#[derive(Clone, Copy)]
pub(super) struct Camera {
    distance: f32,
    focal: f32,
    pub(super) widen: f64,
    sin: f32,
    cos: f32,
    position_delta: [f32; 3],
    axes: Option<[[f32; 3]; 3]>,
}

impl Camera {
    pub(super) fn new(aspect: f32) -> Self {
        let ratio_fix = ((aspect - 4. / 3.) * 2.25).clamp(0., 1.);
        let distance = 8. + ratio_fix;
        // ResetCamera looks from (0, 9, distance) at (0, -5.5, -20).
        let pitch = 14.5_f32.atan2(20. + distance);
        let fov = 65. - 15. * ratio_fix;
        let (sin, cos) = pitch.sin_cos();

        Self {
            distance,
            widen: 0.,
            focal: HEIGHT * 0.5 / (fov * 0.5).to_radians().tan(),
            sin,
            cos,
            position_delta: [0.; 3],
            axes: None,
        }
    }

    pub(super) fn set_pose(&mut self, pose: Option<crate::chart::CameraPose>) {
        self.position_delta = pose.map_or([0.; 3], |p| p.movement);
        self.axes = pose
            .filter(|p| !p.automatic_tilt && p.rotation != [0.; 3])
            .map(|p| {
                let [pitch, yaw, roll] = p.rotation.map(f32::to_radians);
                let (sp, cp) = (self.sin.atan2(self.cos) + pitch).sin_cos();
                let (sy, cy) = (std::f32::consts::PI + yaw).sin_cos();
                let (sr, cr) = roll.sin_cos();
                let rotate_z = |[x, y, z]: [f32; 3]| [cr * x - sr * y, sr * x + cr * y, z];
                [
                    rotate_z([cy, 0., -sy]),
                    rotate_z([sy * sp, cp, cy * sp]),
                    rotate_z([sy * cp, -sp, cy * cp]),
                ]
            });
    }

    fn offset(&self) -> f32 {
        4.5 * self.widen as f32
    }

    pub(super) fn chart_x(&self) -> f64 {
        0.5 - f64::from(self.position_delta[0]) / 8.5
    }

    pub(super) fn height(&self) -> f32 {
        9. + self.offset() + self.position_delta[1]
    }

    pub(super) fn near_ground(&self) -> f64 {
        -f64::from(self.distance + self.offset() + self.position_delta[2]) / 100.
    }

    fn camera_space(&self, x: f64, h: f64, z: f64) -> [f32; 3] {
        let dx = (0.5 - x as f32) * 8.5 - self.position_delta[0];
        let dy = h as f32 - self.height();
        let dz = self.distance + self.offset() + self.position_delta[2] + 100. * z as f32;
        if let Some(axes) = self.axes {
            return axes.map(|[a, b, c]| a * dx + b * dy - c * dz);
        }
        [
            -dx,
            dy * self.cos + dz * self.sin,
            dz * self.cos - dy * self.sin,
        ]
    }

    pub(super) fn depth(&self, x: f64, h: f64, z: f64) -> f32 {
        self.camera_space(x, h, z)[2]
    }

    pub(super) fn project(&self, width: f32, x: f64, height: f64, z: f64) -> Spot {
        let [horizontal, vertical, depth] = self.camera_space(x, height, z);
        let scale = self.focal / depth.max(0.01);

        Spot {
            p: [
                width / 2. + horizontal * scale,
                HEIGHT / 2. - vertical * scale,
            ],
            k: scale / (HEIGHT * 0.07),
            depth,
        }
    }
}

impl Scene<'_> {
    pub(crate) fn update_tilt(&mut self, chart: &Chart, now: f64) {
        let pose = chart.controls.movement.at(now);
        self.camera.set_pose(pose);
        if pose.is_some_and(|p| !p.automatic_tilt) {
            self.tilt = 0.;
            self.previous_ms = Some(now);
            return;
        }
        let target = chart
            .groups
            .iter()
            .filter(|g| !g.noinput && g.is_visible_at(now))
            .flat_map(|g| g.visible(now, now))
            .filter_map(|n| match &n.kind {
                Kind::Arc(a) if !a.trace && (n.t as f64) <= now && now < n.end as f64 => {
                    Some(2. * a.point(n.phase(now))[0] - 1.)
                }
                _ => None,
            })
            .sum::<f64>()
            .clamp(-1., 1.) as f32
            * 0.05;
        let dt = self
            .previous_ms
            .map_or(1., |last| ((now - last) / 1000.).clamp(0., 1.)) as f32;
        let difference = target - self.tilt;
        if difference.abs() <= 0.001 {
            self.tilt = target;
        } else {
            self.tilt += difference * (8. * dt).min(1.);
        }
        self.previous_ms = Some(now);
    }

    pub(super) fn roll_playfield(&mut self, first: usize) {
        if self.tilt.abs() < 0.0001 {
            return;
        }
        let roll = self.roll();
        for v in &mut self.vertices[first..] {
            v.xy = roll(v.xy);
        }
    }

    pub(super) fn roll(&self) -> impl Fn(Pt) -> Pt + use<> {
        // Transform.LookAt uses (tilt, 1 - tilt, 0) as the world up vector.
        let angle = self.tilt.atan2((1. - self.tilt) * self.camera.cos);
        let (sin, cos) = angle.sin_cos();
        let center = [self.w / 2., HEIGHT / 2.];
        move |p| {
            let x = p[0] - center[0];
            let y = p[1] - center[1];
            [center[0] + x * cos - y * sin, center[1] + x * sin + y * cos]
        }
    }
}
