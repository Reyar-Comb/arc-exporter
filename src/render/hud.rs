use super::*;

const SCORE: [&str; 10] = [
    "score0", "score1", "score2", "score3", "score4", "score5", "score6", "score7", "score8",
    "score9",
];
const COMBO: [&str; 10] = [
    "combo0", "combo1", "combo2", "combo3", "combo4", "combo5", "combo6", "combo7", "combo8",
    "combo9",
];

fn displayed_score(judged: &[i32], total: f64, now: f64) -> usize {
    // ArcScoreManager's 500 ms scoreBuffer applies to the base score only.
    let recent = judged.partition_point(|&t| f64::from(t) <= now - 500.);
    let pending: f64 = judged[recent..]
        .iter()
        .map(|&t| 1. - (now - f64::from(t)) / 500.)
        .sum();
    let combo = judged.len() as f64;
    (combo + (combo - pending) * (10_000_000. / total)).floor() as usize
}

impl Scene<'_> {
    pub(super) fn digits(
        &mut self,
        value: usize,
        count: usize,
        names: &[&str; 10],
        center: Pt,
        metrics: [f32; 2],
        color: Color,
    ) {
        let [height, advance] = metrics;
        let mut value = value;
        let mut x = center[0] + (count as f32 - 1.) * advance / 2.;

        for _ in 0..count {
            let sprite = self.skin.get(names[value % 10]);
            let width = sprite.aspect * height;
            self.rect(
                x - width / 2.,
                center[1] - height / 2.,
                width,
                height,
                sprite,
                color,
            );

            x -= advance;
            value /= 10;
        }
    }

    pub(super) fn combo(&mut self, combo: usize) {
        let combo_scale = (self.w / 1280.).min(HEIGHT / 720.);

        if combo >= 2 {
            let digits = combo.ilog10() as usize + 1;
            self.digits(
                combo,
                digits,
                &COMBO,
                [self.w / 2., HEIGHT / 2. + 60. * combo_scale],
                [128. * combo_scale, 58.5 * combo_scale],
                [120, 60, 120, 191],
            );
        }
    }

    pub(super) fn hud(&mut self, chart: &Chart, combo: usize, now: f64, progress: f64) {
        let total = chart.ticks.len().max(1) as f64;
        let scale = (self.w / 1920.).min(HEIGHT / 1080.);
        let score = displayed_score(&chart.ticks[..combo], total, now);
        self.info(score, progress.clamp(0., 1.) as f32, scale);
        self.img(
            "Pause",
            -105. * scale,
            25. * scale,
            355.5 * scale,
            154.7 * scale,
            WHITE,
        );
        self.gauge(combo, chart.ticks.len(), scale);
    }

    // Positions are relative to One's 616 × 314 score panel.
    fn info(&mut self, score: usize, progress: f32, s: f32) {
        let x = self.w - (616. - 43.) * s;
        let y = 30. * s;

        let icon = |scene: &mut Self, key, left, top, width, height| {
            scene.img(key, x + left * s, y + top * s, width * s, height * s, WHITE);
        };
        icon(self, "Info", 0., 0., 616., 314.);
        icon(self, "cover", 97., 171., 132., 132.);
        icon(self, "badge", 347., 134.5, 226., 49.);
        icon(self, "dot_fr", 250., 299., 17., 17.);
        icon(self, "dot_pm", 281., 299., 17., 17.);
        icon(self, "auto", 302., 297., 96.5, 21.5);

        let track = self.skin.get("white");
        self.rect(
            x + 10. * s,
            y + 134. * s,
            560. * s,
            3. * s,
            track,
            [166, 146, 172, 150],
        );
        self.rect(
            x + 10. * s,
            y + 134. * s,
            560. * s * progress,
            4. * s,
            track,
            [244, 227, 247, 255],
        );
        icon(self, "ProgressGlow", 560. * progress - 2., 125., 22., 20.);

        self.score_text(score, [x + 123.9 * s, y + 111.4 * s], s);

        for (name, left, top, height, max_width) in [
            ("hud_title", 246., 193., 44., 304.),
            ("hud_artist", 246., 240., 36., 304.),
            ("hud_rating", 466., 141., 30., 57.),
        ] {
            let sprite = self.skin.get(name);
            let width = (height * sprite.aspect).min(max_width);
            icon(self, name, left, top, width, height);
        }
    }

    fn score_text(&mut self, score: usize, [mut x, y]: Pt, scale: f32) {
        for place in [10_000_000, 1_000_000, 100_000, 10_000, 1_000, 100, 10, 1] {
            let digit = score / place % 10;
            let glyph = self.skin.score[digit];
            self.img(
                SCORE[digit],
                x + glyph.offset[0] * scale,
                y + glyph.offset[1] * scale,
                glyph.size[0] * scale,
                glyph.size[1] * scale,
                WHITE,
            );
            x += glyph.advance * scale;
        }
    }
}
