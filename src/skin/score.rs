use ab_glyph::{Font, FontArc, ScaleFont, point};
use anyhow::{Context, Result};
use image::{Pixel, Rgba, RgbaImage};

#[derive(Clone, Copy, Default)]
pub(crate) struct GlyphMetrics {
    pub offset: [f32; 2],
    pub size: [f32; 2],
    pub advance: f32,
}

pub(super) struct ScoreAtlas {
    pub images: Vec<(String, RgbaImage)>,
    pub metrics: [GlyphMetrics; 10],
}

impl ScoreAtlas {
    pub fn bake(hud_scale: f32) -> Result<Self> {
        let font = crate::assets::font("Exo-Regular.ttf")?;
        let em = font.units_per_em().context("missing Exo font metrics")?;
        let density = (2. * hud_scale).max(1.);
        // Unity Text specifies 83 points per em. ab_glyph scales by ascender − descender.
        let pixels = 83. * density * font.height_unscaled() / em;
        let mut images = Vec::with_capacity(10);
        let mut metrics = [GlyphMetrics::default(); 10];

        for (digit, metric) in metrics.iter_mut().enumerate() {
            let ch = (b'0' + digit as u8) as char;
            let (image, layout) = glyph(&font, ch, pixels, density)?;
            images.push((format!("score{digit}"), image));
            *metric = layout;
        }
        Ok(Self { images, metrics })
    }
}

fn glyph(font: &FontArc, ch: char, pixels: f32, density: f32) -> Result<(RgbaImage, GlyphMetrics)> {
    let face = font.as_scaled(pixels);
    let glyph = face.scaled_glyph(ch);
    let ink = font
        .outline_glyph(glyph.clone())
        .context("missing score digit")?
        .px_bounds();
    let left = (ink.min.x - 0.8 * density).floor();
    let top = (ink.min.y - 0.8 * density).floor();
    let width = (ink.max.x + 4.8 * density).ceil() - left;
    let height = (ink.max.y + 4.8 * density).ceil() - top;
    let mut image = RgbaImage::new(width as u32, height as u32);

    // The One score text's Outline and Shadow components share this ink color.
    let dark = [49, 37, 59];
    for (dx, dy, rgb) in [
        (4., 4., dark),
        (-0.8, -0.8, dark),
        (-0.8, 0.8, dark),
        (0.8, -0.8, dark),
        (0.8, 0.8, dark),
        (0., 0., [255; 3]),
    ] {
        let mut layer = glyph.clone();
        layer.position = point(dx * density - left, dy * density - top);
        let outline = font.outline_glyph(layer).context("missing score outline")?;
        let origin = outline.px_bounds().min;
        outline.draw(|x, y, coverage| {
            let dest = image.get_pixel_mut(origin.x as u32 + x, origin.y as u32 + y);
            dest.blend(&Rgba([
                rgb[0],
                rgb[1],
                rgb[2],
                (coverage * 255.).round() as u8,
            ]));
        });
    }

    let metrics = GlyphMetrics {
        offset: [left / density, top / density],
        size: [width / density, height / density],
        advance: face.h_advance(glyph.id) / density,
    };
    Ok((image, metrics))
}
