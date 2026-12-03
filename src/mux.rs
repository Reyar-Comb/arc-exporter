use crate::audio::Track;
use anyhow::{Context, Result};
use ffmpeg_next::{self as av, Packet, Rational, Rescale, codec, format};
use std::path::Path;

fn add_track(
    output: &mut format::context::Output,
    params: codec::Parameters,
    base: Rational,
) -> Result<usize> {
    let mut stream = output.add_stream(av::encoder::find(codec::Id::None))?;
    stream.set_parameters(params);
    stream.set_time_base(base);
    Ok(stream.index())
}

#[derive(Clone, Copy)]
struct Target {
    index: usize,
    source: Rational,
    output: Rational,
}

impl Target {
    fn write(&self, mut packet: Packet, out: &mut format::context::Output) -> Result<()> {
        packet.rescale_ts(self.source, self.output);
        packet.set_position(-1);
        packet.set_stream(self.index);
        Ok(packet.write_interleaved(out)?)
    }
}

pub(crate) struct VideoFormat {
    pub params: codec::Parameters,
    pub time_base: Rational,
    pub rate: Rational,
}

#[cfg(target_os = "macos")]
pub(crate) fn from_file(video: &Path, audio: &[Track], path: &Path, frames: usize) -> Result<u64> {
    let mut input = format::input(video)?;
    let source = input
        .streams()
        .best(av::media::Type::Video)
        .context("missing encoded video stream")?;
    let index = source.index();
    let video = VideoFormat {
        params: source.parameters(),
        time_base: source.time_base(),
        rate: source.rate(),
    };

    let packets = std::iter::from_fn(|| {
        loop {
            let mut packet = Packet::empty();
            match packet.read(&mut input) {
                Ok(()) if packet.stream() == index => return Some(Ok(packet)),
                Ok(()) => continue,
                Err(av::Error::Eof) => return None,
                Err(e) => return Some(Err(e.into())),
            }
        }
    });
    write(path, video, packets, audio, frames)
}

/// Reserve space for the movie index so FFmpeg can place it first without moving the media data.
pub(crate) fn index_reserve(frames: usize, audio: &[Track]) -> u64 {
    let packets = audio
        .iter()
        .map(|track| track.packets.len() as u64)
        .sum::<u64>();
    32_768 + 48 * (frames as u64 + packets)
}

fn header(
    out: &mut format::context::Output,
    video: VideoFormat,
    audio: &[Track],
    frames: usize,
) -> Result<(Target, Vec<Target>)> {
    let vi = add_track(out, video.params, video.time_base)?;
    out.stream_mut(vi).unwrap().set_rate(video.rate);

    let mut sound = Vec::with_capacity(audio.len());
    for (i, track) in audio.iter().enumerate() {
        let index = add_track(out, track.params.clone(), track.time_base)?;
        let mut stream = out.stream_mut(index).unwrap();
        let mut tags = av::Dictionary::new();
        tags.set("handler_name", track.name);
        stream.set_metadata(tags);
        // The binding exposes AVStream.disposition for reading only.
        unsafe {
            (*stream.as_mut_ptr()).disposition = if i == 0 {
                av::ffi::AV_DISPOSITION_DEFAULT
            } else {
                0
            };
        }
        sound.push((index, track.time_base));
    }

    let mut metadata = av::Dictionary::new();
    metadata.set("comment", "arc-exporter");
    out.set_metadata(metadata);

    let mut options = av::Dictionary::new();
    if let Ok(reserve) = i32::try_from(index_reserve(frames, audio)) {
        options.set("moov_size", &reserve.to_string());
    } else {
        options.set("movflags", "+faststart");
    }
    out.write_header_with(options)?;

    // FFmpeg finalizes stream time bases while writing the header.
    let target = |index, source| Target {
        index,
        source,
        output: out.stream(index).unwrap().time_base(),
    };
    let sound = sound.into_iter().map(|(i, base)| target(i, base)).collect();
    Ok((target(vi, video.time_base), sound))
}

pub(crate) fn write(
    path: &Path,
    video: VideoFormat,
    packets: impl Iterator<Item = Result<Packet>>,
    audio: &[Track],
    frames: usize,
) -> Result<u64> {
    let mut out = format::output(path)?;
    let (vid, sound) = header(&mut out, video, audio, frames)?;
    let mut sound: Vec<_> = sound
        .into_iter()
        .zip(audio)
        .map(|(target, track)| (target, track.packets.iter().peekable()))
        .collect();

    let mut video_bytes = 0;
    let mut count = 0;
    for packet in packets {
        crate::cancel::check()?;
        let packet = packet?;
        video_bytes += packet.size() as u64;
        count += 1;
        let time = packet.dts().context("missing video DTS")?;
        for (target, packets) in &mut sound {
            let until = time.rescale(vid.source, target.source);
            while packets
                .peek()
                .is_some_and(|p| p.dts().is_some_and(|t| t <= until))
            {
                target.write(packets.next().unwrap().clone(), &mut out)?;
            }
        }
        vid.write(packet, &mut out)?;
    }

    crate::cancel::check()?;
    anyhow::ensure!(
        count == frames,
        "encoder produced {count} packets for {frames} frames"
    );
    for (target, mut packets) in sound {
        packets.try_for_each(|p| target.write(p.clone(), &mut out))?;
    }
    out.write_trailer()?;
    Ok(video_bytes)
}
