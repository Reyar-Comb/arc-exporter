use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, RgbImage, RgbaImage};
use rabex::{
    files::{
        SerializedFile,
        bundlefile::{BundleFileReader, ExtractionConfig},
    },
    objects::ClassId,
    typetree::typetree_cache::TypeTreeCache,
};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Cursor,
    path::Path,
};

pub(super) const TEXTURES: &[&str] = &[
    "ArcBody",
    "ArcBodyHighlight",
    "ArcCap",
    "ArcTapShadow",
    "DiffBeyond",
    "DiffFuture",
    "DiffPast",
    "DiffPresent",
    "HeightIndicator",
    "HoldNote",
    "HoldNoteDark",
    "HoldNoteDarkHighlight",
    "HoldNoteHighlight",
    "Info",
    "LaneHit",
    "Pause",
    "ProgressGlow",
    "ShutterL",
    "ShutterR",
    "SkyInputLabel",
    "SkyInputLine",
    "SongJacketDark",
    "SongJacketLight",
    "SongLoadShadow",
    "SongSelectRandom",
    "TapNote",
    "TapNoteDark",
    "arcahv-debris",
    "arcahv-srt",
    "auto",
    "base_conflict",
    "base_light",
    "bg_darken",
    "dot_fr",
    "dot_pm",
    "hit_pure",
    "hp_bar",
    "hp_bar_clear",
    "hp_bar_hard",
    "hp_bar_overflow",
    "hp_bar_overflow_clear",
    "hp_base",
    "hp_glow",
    "hp_grid",
    "hp_top",
    "hp_top_red",
    "note_conflict",
    "note_light",
    "particle_arc",
    "redline",
    "tap_d",
    "tap_l",
    "title_back",
    "track",
    "track_critical_extra_dark",
    "track_critical_line",
    "track_dark",
    "track_extralane_dark",
    "track_extralane_light",
    "track_lane_divider",
];

pub(super) const FONTS: &[(&str, &str)] = &[
    ("Exo-Regular", "ttf"),
    ("Exo-SemiBold", "ttf"),
    ("GeosansLight-Bold", "ttf"),
    ("Kazesawa-Regular", "ttf"),
    ("Kazesawa-Semibold", "ttf"),
    ("NotoSansCJKsc-Regular", "otf"),
];

#[derive(Deserialize)]
struct Texture {
    #[serde(rename = "m_Name")]
    name: String,
    #[serde(rename = "m_Width")]
    width: i32,
    #[serde(rename = "m_Height")]
    height: i32,
    #[serde(rename = "m_TextureFormat")]
    format: i32,
    #[serde(rename = "image data")]
    pixels: Vec<u8>,
    #[serde(rename = "m_StreamData")]
    stream: Stream,
}

#[derive(Deserialize)]
struct Stream {
    path: String,
    offset: u64,
    size: u32,
}

#[derive(Deserialize)]
struct Font {
    #[serde(rename = "m_Name")]
    name: String,
    #[serde(rename = "m_FontData", deserialize_with = "font_bytes")]
    bytes: Vec<u8>,
}

// Unity serializes font bytes as a vector of one-byte chars.
fn font_bytes<'de, D: serde::Deserializer<'de>>(de: D) -> std::result::Result<Vec<u8>, D::Error> {
    struct Bytes;
    impl<'de> serde::de::Visitor<'de> for Bytes {
        type Value = Vec<u8>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Unity font data")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Vec<u8>, A::Error> {
            let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(byte) = seq.next_element::<char>()? {
                bytes.push(byte as u8);
            }
            Ok(bytes)
        }
    }
    de.deserialize_seq(Bytes)
}

#[derive(Deserialize)]
pub(super) struct Clip {
    #[serde(rename = "m_Name")]
    name: String,
    #[serde(rename = "m_Resource")]
    pub(super) resource: Bank,
    #[serde(rename = "m_Frequency")]
    pub(super) rate: i32,
    #[serde(rename = "m_Channels")]
    pub(super) channels: i32,
}

#[derive(Deserialize)]
pub(super) struct Bank {
    #[serde(rename = "m_Source")]
    pub(super) source: String,
    #[serde(rename = "m_Offset")]
    pub(super) offset: u64,
    #[serde(rename = "m_Size")]
    pub(super) size: u64,
}

type Bundle = BundleFileReader<Cursor<Vec<u8>>>;

fn write_texture(
    texture: Texture,
    bundle: &Bundle,
    streams: &mut HashMap<String, Vec<u8>>,
    dir: &Path,
) -> Result<()> {
    let bytes = if texture.stream.path.is_empty() {
        texture.pixels.as_slice()
    } else {
        let stream = &texture.stream;
        if !streams.contains_key(&stream.path) {
            let data = bundle
                .read_at(&stream.path)?
                .with_context(|| format!("missing texture stream {}", stream.path))?;
            streams.insert(stream.path.clone(), data);
        }
        let start = usize::try_from(stream.offset)?;
        let end = start
            .checked_add(stream.size as usize)
            .context("invalid texture stream offsets")?;
        streams[&stream.path]
            .get(start..end)
            .context("texture outside its stream")?
    };
    let (width, height) = (
        u32::try_from(texture.width)?,
        u32::try_from(texture.height)?,
    );
    let image = match texture.format {
        3 => RgbImage::from_raw(width, height, bytes.to_vec()).map(DynamicImage::ImageRgb8),
        4 => RgbaImage::from_raw(width, height, bytes.to_vec()).map(DynamicImage::ImageRgba8),
        format => bail!(
            "unsupported Unity texture format {format} for {}",
            texture.name
        ),
    }
    .context("incomplete texture pixels")?;
    image
        .flipv()
        .save(dir.join(format!("{}.png", texture.name)))?;
    Ok(())
}

pub(super) fn extract(data: &Path, pack: &Path) -> Result<HashMap<String, Clip>> {
    let skin = pack.join("skin");
    let mut missing: HashSet<_> = TEXTURES.iter().copied().collect();
    for &name in TEXTURES {
        let filename = format!("{name}.png");
        let source = data.join("StreamingAssets/Scenecontrol").join(&filename);
        if source.is_file() {
            fs::copy(source, skin.join(filename))?;
            missing.remove(name);
        }
    }

    let file = Cursor::new(fs::read(data.join("data.unity3d"))?);
    let bundle = BundleFileReader::from_reader(file, &ExtractionConfig::default())?;
    let types = TypeTreeCache::embedded();
    let mut fonts: HashMap<String, Vec<u8>> = HashMap::new();
    let mut cues = HashMap::new();

    for entry in bundle
        .files()
        .iter()
        .filter(|e| e.path.ends_with(".assets"))
    {
        crate::cancel::check()?;
        let bytes = bundle.read_entry(entry)?;
        let mut reader = Cursor::new(bytes.as_ref());
        let file = SerializedFile::from_reader(&mut reader)?;
        let mut streams = HashMap::new();
        for obj in file.objects() {
            match obj.m_ClassID {
                ClassId::Texture2D => {
                    let texture: Texture = file.read(obj, &types, &mut reader)?;
                    if missing.remove(texture.name.as_str()) {
                        write_texture(texture, &bundle, &mut streams, &skin)?;
                    }
                }
                ClassId::Font => {
                    let font: Font = file.read(obj, &types, &mut reader)?;
                    if font.bytes.is_empty() || !FONTS.iter().any(|(name, _)| *name == font.name) {
                        continue;
                    }
                    // One's score uses the smaller Exo Regular face. The other fonts also have reduced subsets.
                    let prefer = fonts.get(&font.name).is_none_or(|old| {
                        if font.name == "Exo-Regular" {
                            font.bytes.len() < old.len()
                        } else {
                            font.bytes.len() > old.len()
                        }
                    });
                    if prefer {
                        fonts.insert(font.name, font.bytes);
                    }
                }
                ClassId::AudioClip => {
                    let clip: Clip = file.read(obj, &types, &mut reader)?;
                    if matches!(clip.name.as_str(), "song_confirm" | "shutter_open") {
                        cues.entry(clip.name.clone()).or_insert(clip);
                    }
                }
                _ => {}
            }
        }
    }
    ensure!(
        missing.is_empty(),
        "missing Arcade-One textures: {missing:?}"
    );
    for &(name, ext) in FONTS {
        let bytes = fonts
            .remove(name)
            .with_context(|| format!("missing font {name}"))?;
        fs::write(pack.join("fonts").join(format!("{name}.{ext}")), bytes)?;
    }
    Ok(cues)
}
