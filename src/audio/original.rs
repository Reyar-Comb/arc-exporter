//! Preserve the song as an independent MP4 audio track, including its native sample clock.
use super::{
    Mix, Track,
    decode::Decoder,
    encode::{STEREO_INPUT, receive_packets, stereo_frame},
    filter::AudioFilter,
    opening_audio,
};
use anyhow::{Context, Result, ensure};
use ffmpeg_next::{codec, encoder, format, frame};
use std::cell::Cell;

fn timeline(
    source: &Decoder,
    range: std::ops::Range<i64>,
    lead: i64,
    total: i64,
    packet_size: u32,
    opening: bool,
) -> Result<AudioFilter> {
    let (start, end) = (range.start, range.end);
    let rate = source.rate();
    let body = format!("atrim=start_sample={start}:end_sample={end},asettb=1/{rate},asetpts=N");
    let tail = format!(
        "apad=whole_len={total},aformat=sample_fmts=s32p,asetnsamples=n={}:p=0,asettb=1/{rate},asetpts=N",
        packet_size
    );

    // Only the stereo cue is converted to the source rate and layout. The song
    // stays on its native sample clock through the ALAC encoder.
    if opening {
        let layout = source.layout().bits();
        let format =
            format!("aformat=sample_fmts=s32p:sample_rates={rate}:channel_layouts=0x{layout:x}");
        let effects = format!(
            "[opening]{format},apad,atrim=end_sample={lead},asetpts=N/SR/TB[head];\
             [in]{body},{format}[music];[head][music]concat=n=2:v=0:a=1,{tail}[out]"
        );
        AudioFilter::with_inputs(
            &[("in", &source.filter_args()), ("opening", STEREO_INPUT)],
            &effects,
        )
    } else {
        source.filter(&format!("{body},adelay={lead}S:all=1,{tail}"))
    }
}

pub(super) fn encode(mix: &Mix<'_>) -> Result<Track> {
    let mut source = Decoder::open(mix.music)?;
    let rate = source.rate();
    let samples = |s: f64| (s * f64::from(rate)).round() as i64;
    let start = samples(mix.start);
    let length = samples(mix.len);
    let end = start + length;
    let lead = samples(mix.lead_in);
    let total = lead + length + samples(mix.lead_out);

    let alac = encoder::find(codec::Id::ALAC).context("FFmpeg lacks the ALAC encoder")?;
    let mut codec = codec::Context::new_with_codec(alac).encoder().audio()?;
    codec.set_time_base((1, rate as i32));
    codec.set_rate(rate as i32);
    codec.set_channel_layout(source.layout());
    codec.set_format(format::Sample::I32(format::sample::Type::Planar));
    codec.set_flags(codec::flag::Flags::GLOBAL_HEADER);
    let mut encoder = codec.open_as(alac)?;

    let opening = lead > 0 && mix.gain > 0.;
    let mut timeline = timeline(
        &source,
        start..end,
        lead,
        total,
        encoder.frame_size(),
        opening,
    )?;
    let mut packets = Vec::new();
    let mut write = |f: frame::Audio| {
        encoder.send_frame(&f)?;
        receive_packets(&mut encoder, &mut packets)
    };

    if opening {
        let mut pts = 0;
        opening_audio(mix.lead_in, mix.gain, |block| {
            timeline.push_to("opening", &stereo_frame(block, pts))?;
            pts += block.len() as i64;
            timeline.drain(&mut write)
        })?;
        timeline.finish_input("opening")?;
        timeline.drain(&mut write)?;
    }

    let consumed = Cell::new(0_i64);
    source.frames(
        |f| {
            consumed.set(consumed.get() + f.samples() as i64);
            timeline.push(&f)?;
            timeline.drain(&mut write)
        },
        || consumed.get() >= end,
    )?;
    ensure!(end - consumed.get() < 2048, "source music ended early");
    timeline.finish()?;
    timeline.drain(write)?;
    encoder.send_eof()?;
    receive_packets(&mut encoder, &mut packets)?;

    Ok(Track {
        name: "Original music",
        params: codec::Parameters::from(&encoder),
        time_base: encoder.time_base(),
        packets,
    })
}
