mod decode;
mod encode;
mod filter;
mod original;

use crate::assets;
use crate::chart::{Chart, Sound};
use anyhow::{Result, ensure};
pub(crate) use decode::{duration, read};
pub(crate) use encode::Track;
pub(crate) use filter::AudioFilter;
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
};

const RATE: i32 = 48_000;
type Stereo = (f32, f32);

fn pcm_samples(bytes: &[u8]) -> Vec<Stereo> {
    let (channels, _) = bytes.as_chunks::<4>();
    let (stereo, _) = channels.as_chunks::<2>();
    stereo
        .iter()
        .map(|&[left, right]| (f32::from_le_bytes(left), f32::from_le_bytes(right)))
        .collect()
}

fn custom_sound(dir: &Path, name: &str) -> Result<PathBuf> {
    let stem = name.strip_suffix("_wav").unwrap_or(name);
    let mut components = Path::new(stem).components();
    ensure!(
        matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none(),
        "invalid effect name {name}"
    );

    Ok(dir.join(format!("{stem}.wav")))
}

fn app_sound(app: &Path, filename: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let win = app.join("Arcade-One_Data/StreamingAssets").join(filename);
        if win.is_file() {
            return win;
        }
    }
    app.join("Contents/Resources/Data/StreamingAssets")
        .join(filename)
}

fn load_sound(key: &Sound, dir: &Path, app: Option<&Path>) -> Result<Vec<Stereo>> {
    let path = match (key, app) {
        (Sound::Tap, None) => return Ok(pcm_samples(&assets::read("audio", "tap.f32le")?)),
        (Sound::Arc, None) => return Ok(pcm_samples(&assets::read("audio", "arc.f32le")?)),
        (Sound::Tap, Some(app)) => app_sound(app, "tap.wav"),
        (Sound::Arc, Some(app)) => app_sound(app, "arc.wav"),
        (Sound::Custom(name), _) => custom_sound(dir, name)?,
    };

    let mut samples = Vec::new();
    decode::read(&path, 0..i64::MAX, |block| {
        samples.extend_from_slice(block);
        Ok(())
    })?;
    Ok(samples)
}

fn add_block(dst: &mut [Stereo], position: i64, onset: i64, src: &[Stereo], gain: f32) {
    let begin = position.max(onset);
    let end = (position + dst.len() as i64).min(onset + src.len() as i64);
    if begin >= end {
        return;
    }

    let target = (begin - position) as usize;
    let source = (begin - onset) as usize;
    let count = (end - begin) as usize;

    for ((left, right), (l, r)) in dst[target..target + count]
        .iter_mut()
        .zip(&src[source..source + count])
    {
        *left += l * gain;
        *right += r * gain;
    }
}

struct Impacts<'a> {
    sounds: HashMap<&'a Sound, Vec<Stereo>>,
    events: Vec<(i64, &'a Sound)>,
    longest: i64,
    gain: f32,
}

impl<'a> Impacts<'a> {
    fn prepare(mix: &Mix<'a>) -> Result<Self> {
        let start = decode::at(mix.start);
        let end = decode::at(mix.len);
        let events: Vec<_> = mix
            .chart
            .sounds
            .iter()
            .filter(|_| mix.gain > 0.)
            .map(|(t, s)| {
                (
                    (i64::from(*t) + i64::from(mix.chart.offset)) * 48 - start,
                    s,
                )
            })
            .take_while(|(t, _)| *t < end)
            .collect();

        let keys: HashSet<_> = events.iter().map(|&(_, s)| s).collect();
        let sounds: HashMap<_, _> = keys
            .into_par_iter()
            .map(|s| Ok((s, load_sound(s, mix.dir, mix.app)?)))
            .collect::<Result<_>>()?;

        let longest = sounds.values().map(Vec::len).max().unwrap_or(0) as i64;

        Ok(Self {
            events,
            sounds,
            longest,
            gain: mix.gain,
        })
    }

    fn apply(&self, position: i64, block: &mut [Stereo]) {
        let start = self
            .events
            .partition_point(|(t, _)| *t + self.longest <= position);
        let end = position + block.len() as i64;
        for &(t, key) in self.events[start..].iter().take_while(|(t, _)| *t < end) {
            add_block(block, position, t, &self.sounds[key], self.gain);
        }
    }
}

pub(crate) struct Mix<'a> {
    pub chart: &'a Chart,
    pub dir: &'a Path,
    pub app: Option<&'a Path>,
    pub music: &'a Path,
    pub start: f64,
    pub len: f64,
    pub gain: f32,
    pub hitsounds_first: bool,
    pub lead_in: f64,
    pub lead_out: f64,
}

/// Emit exactly the requested lead-in on the mix clock, including any silence after the cue.
fn opening_audio(
    seconds: f64,
    gain: f32,
    mut emit: impl FnMut(&[Stereo]) -> Result<()>,
) -> Result<()> {
    let frames = decode::at(seconds).max(0) as usize;
    let cue = assets::read("audio", "opening.i16le")?;
    let mut source = cue.as_chunks::<4>().0.iter();
    let mut block = [(0., 0.); 1024];
    let scale = gain / 32768.;

    for start in (0..frames).step_by(block.len()) {
        let count = (frames - start).min(block.len());
        let block = &mut block[..count];
        block.fill((0., 0.));
        for (dst, bytes) in block.iter_mut().zip(&mut source) {
            let sample = |lo, hi| f32::from(i16::from_le_bytes([lo, hi])) * scale;
            *dst = (sample(bytes[0], bytes[1]), sample(bytes[2], bytes[3]));
        }
        emit(block)?;
    }
    Ok(())
}

impl Mix<'_> {
    pub fn encode(&self) -> Result<Vec<Track>> {
        if self.gain == 0. {
            return Ok(vec![original::encode(self)?]);
        }

        let (music, mixed) = rayon::join(
            || crate::cancel::worker(|| original::encode(self)),
            || crate::cancel::worker(|| self.encode_mix()),
        );
        let (music, mixed) = crate::cancel::results(music, mixed)?;
        if self.hitsounds_first {
            Ok(vec![mixed, music])
        } else {
            Ok(vec![music, mixed])
        }
    }

    fn encode_mix(&self) -> Result<Track> {
        let hits = Impacts::prepare(self)?;
        let mut aac = encode::Aac::new(!hits.events.is_empty())?;

        let start = decode::at(self.start);
        let frames = decode::at(self.len);
        let mut cursor = 0;
        let mut buffer = Vec::new();

        if self.lead_in > 0. {
            opening_audio(self.lead_in, self.gain, |block| aac.push(block))?;
        }
        decode::read(self.music, start..start + frames, |music| {
            buffer.clear();
            buffer.extend_from_slice(music);
            hits.apply(cursor, &mut buffer);
            aac.push(&buffer)?;
            cursor += buffer.len() as i64;
            Ok(())
        })?;

        // Containers can round up duration by a fraction of a codec frame.
        ensure!(
            frames - cursor < 2048,
            "audio ended {} samples before the requested clip",
            frames - cursor
        );
        let end = frames + decode::at(self.lead_out);
        while cursor < end {
            buffer.clear();
            buffer.resize((end - cursor).min(1024) as usize, (0., 0.));
            hits.apply(cursor, &mut buffer);
            aac.push(&buffer)?;
            cursor += buffer.len() as i64;
        }

        aac.finish()
    }
}
