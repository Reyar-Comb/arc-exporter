use super::*;

impl Scene<'_> {
    // The shutters have a shared point at 44% of the screen height.
    pub fn opening(&mut self, seconds: f64) {
        let left = self.skin.get("ShutterL");
        let right = self.skin.get("ShutterR");
        let h = HEIGHT.max(self.w / 1.68);
        let y = (HEIGHT - h) / 2.;
        let t = ((seconds - 4.35) / 0.55).clamp(0., 1.) as f32;
        let close = (1. - seconds / 0.30).clamp(0., 1.) as f32;
        let ease = t * t * (3. - 2. * t) + close * close;
        let seam = self.w / 2. + 0.598 * h;
        let offset = ease * (self.w + h) / 2.;

        let lx = seam - h * left.aspect - offset;
        let rx = seam - 0.371 * h + offset;
        // Wide viewports can extend beyond the painted exterior of each door.
        if lx > 0. {
            let edge = Sprite {
                uv: [left.uv[0], left.uv[1], left.uv[0], left.uv[3]],
                ..left
            };
            self.rect(0., y, lx, h, edge, WHITE);
        }
        let end = rx + h * right.aspect;
        if end < self.w {
            let edge = Sprite {
                uv: [right.uv[2], right.uv[1], right.uv[2], right.uv[3]],
                ..right
            };
            self.rect(end, y, self.w - end, h, edge, WHITE);
        }
        self.rect(lx, y, h * left.aspect, h, left, WHITE);
        self.rect(rx, y, h * right.aspect, h, right, WHITE);
        let shade = self.skin.get("SongLoadShadow");
        self.rect(lx, y + 0.087 * h, h * left.aspect, h * 0.63, shade, WHITE);

        let center = self.w / 2. - offset;
        let cover = h * 0.446;
        let top = y + 0.144 * h;
        self.img(
            "SongJacketLight",
            center - cover * 0.50 + 0.013 * h,
            top + 0.013 * h,
            cover * 1.05,
            cover * 1.05,
            WHITE,
        );
        self.img("cover", center - cover / 2., top, cover, cover, WHITE);

        let artist = self.skin.get("artist");
        let size = 0.041 * h;
        let width = (size * artist.aspect).min((self.w / 2. - cover / 2. - 16.).max(1.));
        self.rect(
            center - cover / 2. - 0.018 * h - width,
            top + 0.11 * h,
            width,
            size,
            artist,
            WHITE,
        );
        self.img(
            "music_label",
            center - cover / 2. - 0.070 * h,
            top + 0.089 * h,
            0.047 * h,
            0.025 * h,
            [255, 255, 255, 195],
        );

        let title = self.skin.get("title");
        let height = h * 0.095;
        let width = (title.aspect * height).min(self.w - 8.);
        self.img(
            "title_back",
            center - self.w / 2.,
            top + cover + 0.026 * h,
            self.w,
            height,
            WHITE,
        );
        self.rect(
            center - width / 2. + 1.5,
            top + cover + 0.021 * h + 2.,
            width,
            height,
            title,
            [45, 39, 51, 230],
        );
        self.rect(
            center - width / 2.,
            top + cover + 0.021 * h,
            width,
            height,
            title,
            WHITE,
        );
    }
}
