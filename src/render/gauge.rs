use super::*;

const HP: [&str; 10] = [
    "hp0", "hp1", "hp2", "hp3", "hp4", "hp5", "hp6", "hp7", "hp8", "hp9",
];

fn recollection(combo: usize, total: usize, level_eleven: bool) -> f32 {
    let gain = match total {
        0 => return 0.,
        1..400 => 80. / total as f32 + 0.2,
        400..600 => 32. / total as f32 + 0.2,
        _ => 96. / total as f32 + 0.08,
    };
    let multiplier = if level_eleven { 0.8 } else { 1. };
    (combo as f32 * gain * multiplier).min(100.)
}

impl Scene<'_> {
    pub(super) fn gauge(&mut self, combo: usize, total: usize, s: f32) {
        let value = recollection(combo, total, self.skin.level_eleven);
        let origin = 30. * s;
        let center = origin + 27.73 * s;

        self.img(
            "hp_base",
            origin - 13.4575 * s,
            -0.02 * s,
            103.115 * s,
            773.72 * s,
            WHITE,
        );
        let full = self.overflow_gauge && value >= 100.;
        let bar = match (self.overflow_gauge, value >= 70., full) {
            (_, _, true) => "hp_bar_hard",
            (true, true, _) => "hp_bar_overflow_clear",
            (true, false, _) => "hp_bar_overflow",
            (false, true, _) => "hp_bar_clear",
            _ => "hp_bar",
        };

        // Sprites/Cut clips the upper UVs. The art remains at its original scale.
        let fraction = value / 100.;
        let mut region = self.skin.get(bar);
        region.uv[1] += (region.uv[3] - region.uv[1]) * (1. - fraction);
        let height = 730.3 * s;
        let width = height * (39. / 487.) * 1.0179;
        self.rect(
            center - width / 2.,
            height * (1. - fraction),
            width,
            height * fraction,
            region,
            WHITE,
        );

        if !full {
            let top = if self.overflow_gauge {
                "hp_top_red"
            } else {
                "hp_top"
            };
            let w = 222.09 * (39. / 147.) * s;
            let x = center - w / 2.;
            self.img(top, x, -0.65 * s, w, 222.09 * s, [255, 255, 255, 68]);
            let tint = if self.overflow_gauge { 189 } else { 255 };
            self.img(top, x, -0.65 * s, w, 222.09 * s, [tint, tint, tint, 153]);
        }

        let grid_width = height * (39. / 486.) * 1.0281;
        self.img(
            "hp_grid",
            center - grid_width / 2.,
            0.,
            grid_width,
            height,
            [255, 255, 255, 187],
        );
        if value >= 70. {
            self.img(
                "hp_glow",
                center - grid_width / 2.,
                0.,
                grid_width,
                height,
                [255, 255, 255, 53],
            );
        }

        let hp = value.floor() as usize;
        let digits = hp.checked_ilog10().unwrap_or(0) as usize + 1;
        let x = origin + 28.5 * s;
        let y = (706. - (value - 6.).clamp(0., 94.) * (685. / 94.)) * s;
        let metrics = [40. * s, 19. * s];

        for [dx, dy] in [[-1.5, -1.5], [1.5, -1.5], [-1.5, 1.5], [1.5, 1.5]] {
            self.digits(
                hp,
                digits,
                &HP,
                [x + dx * s, y + dy * s],
                metrics,
                [77, 38, 82, 255],
            );
        }
        self.digits(hp, digits, &HP, [x, y], metrics, WHITE);
    }
}
