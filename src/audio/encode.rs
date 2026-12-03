use super::{
    RATE, Stereo,
    filter::{AudioFilter, received},
};
use anyhow::{Context, Result};
use ffmpeg_next::{
    self as av, ChannelLayout, Packet, Rational, codec, encoder, format::sample::Type, frame,
};

pub(crate) struct Track {
    pub name: &'static str,
    pub params: codec::Parameters,
    pub time_base: Rational,
    pub packets: Vec<Packet>,
}

pub(super) const STEREO_INPUT: &str =
    "time_base=1/48000:sample_rate=48000:sample_fmt=flt:channel_layout=stereo";

pub(super) fn stereo_frame(data: &[Stereo], pts: i64) -> frame::Audio {
    let mut frame = frame::Audio::new(
        av::format::Sample::F32(Type::Packed),
        data.len(),
        ChannelLayout::STEREO,
    );
    frame.set_rate(RATE as u32);
    frame.set_pts(Some(pts));
    frame.plane_mut::<Stereo>(0).copy_from_slice(data);
    frame
}

pub(super) struct Aac {
    encoder: encoder::Audio,
    filter: AudioFilter,
    packets: Vec<Packet>,
    samples: i64,
}

impl Aac {
    pub fn new(limit: bool) -> Result<Self> {
        let aac = encoder::find(codec::Id::AAC).context("AAC encoder missing")?;
        let mut codec = codec::Context::new_with_codec(aac).encoder().audio()?;

        codec.set_time_base((1, RATE));
        codec.set_bit_rate(256000);
        codec.set_rate(RATE);
        codec.set_channel_layout(ChannelLayout::STEREO);
        codec.set_format(av::format::Sample::F32(Type::Planar));
        codec.set_flags(codec::flag::Flags::GLOBAL_HEADER);

        let encoder = codec.open_as(aac)?;

        let effects = if limit {
            "alimiter=limit=0.98:level=0:latency=1,"
        } else {
            ""
        };

        let filter = AudioFilter::new(
            STEREO_INPUT,
            &format!(
                "{effects}aformat=sample_fmts=fltp,asetnsamples=n={}:p=0,asetpts=N/SR/TB",
                encoder.frame_size()
            ),
        )?;

        Ok(Self {
            encoder,
            filter,
            packets: Vec::new(),
            samples: 0,
        })
    }

    pub fn push(&mut self, data: &[Stereo]) -> Result<()> {
        let frame = stereo_frame(data, self.samples);
        self.samples += data.len() as i64;

        self.filter.push(&frame)?;
        self.drain_frames()
    }

    fn drain_frames(&mut self) -> Result<()> {
        self.filter.drain(|f| {
            self.encoder.send_frame(&f)?;
            receive_packets(&mut self.encoder, &mut self.packets)
        })
    }

    pub fn finish(mut self) -> Result<Track> {
        self.filter.finish()?;
        self.drain_frames()?;

        self.encoder.send_eof()?;
        receive_packets(&mut self.encoder, &mut self.packets)?;
        Ok(Track {
            name: "Music + hit sounds",
            params: codec::Parameters::from(&self.encoder),
            time_base: self.encoder.time_base(),
            packets: self.packets,
        })
    }
}

pub(super) fn receive_packets(
    encoder: &mut encoder::Audio,
    packets: &mut Vec<Packet>,
) -> Result<()> {
    loop {
        let mut p = Packet::empty();
        if !received(encoder.receive_packet(&mut p))? {
            return Ok(());
        }
        packets.push(p);
    }
}
