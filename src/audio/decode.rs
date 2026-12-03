use super::{
    RATE, Stereo,
    filter::{AudioFilter, received},
};
use anyhow::{Context, Result, ensure};
use ffmpeg_next::{self as av, ChannelLayout, Packet, codec, format, frame, media};
use std::{ops::Range, path::Path};

pub fn duration(path: &Path) -> Result<f64> {
    let input = format::input(path)?;
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .context("no audio stream")?;

    let seconds = if stream.duration() > 0 {
        stream.duration() as f64 * f64::from(stream.time_base())
    } else {
        input.duration() as f64 / 1_000_000.
    };

    ensure!(
        seconds.is_finite() && seconds > 0.,
        "missing audio duration"
    );
    Ok(seconds)
}

pub(super) struct Decoder {
    input: format::context::Input,
    stream: usize,
    codec: codec::decoder::Audio,
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Self> {
        let input = format::input(path).with_context(|| format!("opening {}", path.display()))?;
        let source = input
            .streams()
            .best(media::Type::Audio)
            .context("no audio stream")?;
        let mut decoder = codec::Context::from_parameters(source.parameters())?.decoder();
        decoder.set_packet_time_base(source.time_base());
        let codec = decoder.audio()?;

        Ok(Self {
            stream: source.index(),
            input,
            codec,
        })
    }

    pub fn rate(&self) -> u32 {
        self.codec.rate()
    }

    pub fn layout(&self) -> ChannelLayout {
        let layout = self.codec.channel_layout();
        if layout.is_empty() {
            ChannelLayout::default(self.codec.channels() as i32)
        } else {
            layout
        }
    }

    pub fn filter_args(&self) -> String {
        format!(
            "time_base={}:sample_rate={}:sample_fmt={}:channel_layout=0x{:x}",
            self.codec.packet_time_base(),
            self.rate(),
            self.codec.format().name(),
            self.layout().bits()
        )
    }

    pub fn filter(&self, effects: &str) -> Result<AudioFilter> {
        AudioFilter::new(&self.filter_args(), effects)
    }

    fn feed(&mut self, mut consume: impl FnMut(frame::Audio) -> Result<()>) -> Result<()> {
        loop {
            let mut frame = frame::Audio::empty();
            if !received(self.codec.receive_frame(&mut frame))? {
                return Ok(());
            }
            if frame.channel_layout().bits() == 0 {
                frame.set_channel_layout(ChannelLayout::default(frame.channels() as i32));
            }
            consume(frame)?;
        }
    }
    /// Drain each packet before reading the next. A consumer can stop at a clip boundary.
    pub fn frames(
        &mut self,
        mut consume: impl FnMut(frame::Audio) -> Result<()>,
        mut done: impl FnMut() -> bool,
    ) -> Result<()> {
        while !done() {
            crate::cancel::check()?;
            let mut packet = Packet::empty();
            match packet.read(&mut self.input) {
                Ok(()) if packet.stream() == self.stream => self.codec.send_packet(&packet)?,
                Ok(()) => continue,
                Err(av::Error::Eof) => {
                    self.codec.send_eof()?;
                    return self.feed(consume);
                }
                Err(e) => return Err(e.into()),
            }
            self.feed(&mut consume)?;
        }
        Ok(())
    }
}

/// Read the requested range in resampled stereo frames. Decoding the prefix preserves
/// Vorbis preroll and fractional resampler phase even when clipping between packets.
pub fn read(
    path: &Path,
    range: Range<i64>,
    mut consume: impl FnMut(&[Stereo]) -> Result<()>,
) -> Result<i64> {
    let mut decoder = Decoder::open(path)?;
    let mut resample =
        decoder.filter("aformat=sample_fmts=flt:sample_rates=48000:channel_layouts=stereo")?;
    let cursor = std::cell::Cell::new(0i64);

    let mut emit = |frame: frame::Audio| -> Result<()> {
        let data = frame.plane::<Stereo>(0);
        let begin = (range.start - cursor.get()).clamp(0, data.len() as i64) as usize;
        let end = (range.end - cursor.get()).clamp(0, data.len() as i64) as usize;
        if begin < end {
            consume(&data[begin..end])?;
        }
        cursor.set(cursor.get() + data.len() as i64);
        Ok(())
    };

    decoder.frames(
        |f| {
            resample.push(&f)?;
            resample.drain(&mut emit)
        },
        || cursor.get() >= range.end,
    )?;
    resample.finish()?;
    resample.drain(emit)?;

    Ok((cursor.get().min(range.end) - range.start).max(0))
}

pub fn at(seconds: f64) -> i64 {
    (seconds * RATE as f64).round() as i64
}
