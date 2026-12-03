use super::VideoSettings;
use crate::cli::{Encoder, Transfer};
use crate::mux::VideoFormat;
use anyhow::{Context, Result};
use ffmpeg_next::{self as av, Packet, codec, encoder, format, frame};
use std::{ffi::c_void, sync::mpsc::SyncSender};

pub struct SoftwareEncoder {
    codec: encoder::Video,
    output: SyncSender<Packet>,
    pub error: Option<anyhow::Error>,
}

impl SoftwareEncoder {
    fn open_named(
        name: &str,
        settings: VideoSettings,
        b_frames: usize,
        opts: &[(&str, &str)],
    ) -> Result<encoder::Video> {
        let codec = encoder::find_by_name(name)
            .with_context(|| format!("FFmpeg does not provide {name}"))?;
        let mut builder = codec::Context::new_with_codec(codec).encoder().video()?;

        builder.set_width(settings.width as u32);
        builder.set_height(settings.height as u32);
        builder.set_format(format::Pixel::YUV420P);
        builder.set_time_base((1, settings.fps));
        builder.set_frame_rate(Some((settings.fps, 1)));
        builder.set_bit_rate(settings.bitrate as usize);
        builder.set_gop(2 * settings.fps as u32);
        if !matches!(settings.encoder, Encoder::Av1) {
            builder.set_max_b_frames(b_frames);
        }
        builder.set_colorspace(av::color::Space::BT709);
        builder.set_color_range(av::color::Range::MPEG);
        // Match the transfer applied on the GPU before the video-range YUV conversion.
        unsafe {
            let context = &mut *builder.as_mut_ptr();
            context.color_primaries = av::color::Primaries::BT709.into();
            context.color_trc = match settings.transfer {
                Transfer::Srgb => av::color::TransferCharacteristic::IEC61966_2_1,
                Transfer::Bt709 => av::color::TransferCharacteristic::BT709,
            }
            .into();
        }

        builder.set_flags(codec::flag::Flags::GLOBAL_HEADER);

        let mut options = av::Dictionary::new();
        for &(k, v) in opts {
            options.set(k, v);
        }
        Ok(builder.open_as_with(codec, options)?)
    }

    #[cfg(windows)]
    fn open_windows_hardware(settings: VideoSettings) -> Result<encoder::Video> {
        let candidates: &[(&str, &[(&str, &str)])] = &[
            ("h264_nvenc", &[("preset", "p4"), ("rc", "vbr")]),
            ("h264_amf", &[]),
            ("h264_qsv", &[]),
            ("h264_mf", &[]),
        ];
        let preferred_b = if settings.size_limited { 3 } else { 0 };
        let mut last_error = None;

        for &(name, opts) in candidates {
            match Self::open_named(name, settings, preferred_b, opts) {
                Ok(codec) => return Ok(codec),
                Err(e) if preferred_b > 0 => {
                    if let Ok(codec) = Self::open_named(name, settings, 0, opts) {
                        return Ok(codec);
                    }
                    last_error = Some(e);
                }
                Err(e) => last_error = Some(e),
            }
        }
        Err(last_error
            .unwrap_or_else(|| anyhow::anyhow!("no Windows hardware H.264 encoder available")))
    }

    pub fn open(
        settings: VideoSettings,
        output: SyncSender<Packet>,
    ) -> Result<(Self, VideoFormat)> {
        let hevc = matches!(settings.encoder, Encoder::Hevc);
        let codec = match settings.encoder {
            Encoder::Hevc => Self::open_named(
                "libx265",
                settings,
                4,
                &[
                    ("preset", "veryfast"),
                    ("x265-params", "log-level=error:repeat-headers=0"),
                ],
            )?,
            Encoder::Av1 => Self::open_named(
                "libsvtav1",
                settings,
                0,
                &[("preset", "9"), ("svtav1-params", "tune=0")],
            )?,
            Encoder::X264 => Self::open_named(
                "libx264",
                settings,
                if settings.size_limited { 3 } else { 0 },
                &[("preset", "veryfast")],
            )?,
            #[cfg(windows)]
            Encoder::Hardware | Encoder::Auto => Self::open_windows_hardware(settings)?,
            #[cfg(not(windows))]
            _ => anyhow::bail!("expected a software encoder"),
        };

        let mut params = codec::Parameters::from(&codec);
        if hevc {
            // Parameter sets live in hvcC. Apple players expect the hvc1 sample entry.
            unsafe { (*params.as_mut_ptr()).codec_tag = u32::from_le_bytes(*b"hvc1") };
        }
        let video = VideoFormat {
            params,
            time_base: codec.time_base(),
            rate: (settings.fps, 1).into(),
        };

        Ok((
            Self {
                codec,
                output,
                error: None,
            },
            video,
        ))
    }

    /// The caller owns the I420 planes until this function returns. FFmpeg copies
    /// non-reference-counted input if the encoder needs to retain it.
    unsafe fn encode(&mut self, planes: *const u8, stride: i32, pts: i64) -> Result<()> {
        let mut image = frame::Video::empty();
        image.set_format(format::Pixel::YUV420P);
        image.set_width(self.codec.width());
        image.set_height(self.codec.height());
        image.set_pts(Some(pts));

        let chroma_offset = stride as usize * image.height() as usize;

        unsafe {
            let raw = &mut *image.as_mut_ptr();
            raw.data[0] = planes.cast_mut();
            raw.data[1] = planes.add(chroma_offset).cast_mut();
            raw.data[2] = planes.add(chroma_offset + chroma_offset / 4).cast_mut();
            raw.linesize[0] = stride;
            raw.linesize[1] = stride / 2;
            raw.linesize[2] = stride / 2;
            raw.duration = 1;
        }

        self.codec.send_frame(&image)?;
        self.drain()
    }

    fn drain(&mut self) -> Result<()> {
        loop {
            let mut packet = Packet::empty();
            match self.codec.receive_packet(&mut packet) {
                Ok(()) => {}
                Err(
                    av::Error::Eof
                    | av::Error::Other {
                        errno: av::error::EAGAIN,
                    },
                ) => return Ok(()),
                Err(error) => return Err(error.into()),
            }

            packet.set_duration(1);
            if self.output.send(packet).is_err() {
                crate::cancel::check()?;
                anyhow::bail!("MP4 writer closed before the video ended");
            }
        }
    }

    pub fn finish(&mut self) -> Result<()> {
        self.codec.send_eof()?;
        self.drain()
    }
}

pub unsafe extern "C" fn consume(
    context: *mut c_void,
    planes: *const u8,
    stride: i32,
    pts: i64,
) -> bool {
    // Called synchronously on the render thread, after the Metal command has completed.
    let encoder = unsafe { &mut *context.cast::<SoftwareEncoder>() };
    match unsafe { encoder.encode(planes, stride, pts) } {
        Ok(()) => true,
        Err(error) => {
            encoder.error = Some(error);
            false
        }
    }
}
