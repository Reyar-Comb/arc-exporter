use crate::{project::video_default, video::VideoSettings};
use anyhow::{Result, ensure};
use clap::{Parser, ValueEnum};
use std::{path::PathBuf, time::Duration};

mod time;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Encoder {
    Auto,
    Hardware,
    X264,
    Hevc,
    Av1,
}

impl Encoder {
    pub fn resolve(self, size_limited: bool) -> Self {
        match self {
            Self::Auto
                if size_limited
                    && crate::video::can_play_av1()
                    && ffmpeg_next::encoder::find_by_name("libsvtav1").is_some() =>
            {
                Self::Av1
            }
            Self::Auto
                if size_limited && ffmpeg_next::encoder::find_by_name("libx265").is_some() =>
            {
                Self::Hevc
            }
            Self::Auto if ffmpeg_next::encoder::find_by_name("libx264").is_some() => Self::X264,
            Self::Auto => Self::Hardware,
            explicit => explicit,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            #[cfg(target_os = "macos")]
            Self::Hardware => "VideoToolbox",
            #[cfg(not(target_os = "macos"))]
            Self::Hardware => "Hardware (H.264)",
            Self::X264 => "libx264",
            Self::Hevc => "libx265 (HEVC)",
            Self::Av1 => "SVT-AV1",
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum Transfer {
    Srgb,
    Bt709,
}

/// Render an Arcade-One chart as an MP4 video or a single PNG.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
pub(crate) struct Args {
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Song directory or a specific AFF
    #[arg(default_value = ".")]
    pub input: PathBuf,

    /// Output path (default: the next Rendering/arc-exp-vN.mp4 or .png)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Directory inputs use One's last working difficulty (or 2)
    #[arg(short, long)]
    pub difficulty: Option<u8>,

    /// Output width in pixels (small One presets render at 2× by default)
    #[arg(long)]
    pub width: Option<i32>,

    /// Output height in pixels
    #[arg(long)]
    pub height: Option<i32>,

    /// Frames per second for both full-quality and size-limited exports
    #[arg(long, default_value_t = 120)]
    pub fps: i32,

    /// Video encoder (hevc uses FFmpeg's libx265)
    #[arg(long, value_enum, default_value_t=Encoder::Auto)]
    pub encoder: Encoder,

    /// Output transfer curve (sRGB matches One, BT.709 for video delivery)
    #[arg(long, value_enum, default_value_t = Transfer::Srgb)]
    pub transfer: Transfer,

    /// Video target in Mbps (default scales One's rate with output pixels and fps)
    #[arg(long)]
    pub bitrate: Option<f64>,

    /// Maximum complete MP4 size in decimal MB, including all audio tracks
    #[arg(long, conflicts_with = "bitrate", value_parser = clap::value_parser!(u32).range(1..))]
    pub max_mb: Option<u32>,

    /// Save the frame at this song time, e.g. 47.5, 47500ms or 1:12.500
    #[arg(long, value_name = "TIME", value_parser = time::parse,
        conflicts_with_all = ["start", "duration", "gameplay_only", "encoder", "bitrate", "max_mb", "hitsounds", "sfx_volume", "one_app", "transfer"])]
    pub frame: Option<Duration>,

    /// Clip start on the song timeline, in seconds
    #[arg(long, default_value_t = 0.)]
    pub start: f64,

    /// Length in seconds (default: through the end of the music)
    #[arg(long)]
    pub duration: Option<f64>,

    /// Export the song timeline without the opening and ending hold
    #[arg(long)]
    pub gameplay_only: bool,

    /// Note speed (defaults to the local One preference, otherwise 5.4)
    #[arg(long)]
    pub speed: Option<f64>,

    /// Play the mix of music and hit sounds as the first/default audio track
    #[arg(long)]
    pub hitsounds: bool,

    /// Opening and hit-sound gain (0 exports music alone)
    #[arg(long, default_value_t = 0.65)]
    pub sfx_volume: f32,

    /// Override the imported playfield textures with this skin directory
    #[arg(long)]
    pub skin: Option<PathBuf>,

    /// Override the imported hit sounds with WAVs from this Arcade-One.app
    #[arg(long)]
    pub one_app: Option<PathBuf>,

    /// Replace an existing output only after the new file is complete
    #[arg(long)]
    pub force: bool,
}

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    /// Import graphics, fonts and sound effects from a local Arcade-One.app
    Import(crate::import::Import),
}

fn output_size(width: Option<i32>, height: Option<i32>, preset: (i32, i32)) -> (i32, i32) {
    let (w, h) = preset;
    if width.is_none() && height.is_none() && w.max(h) < 1920 && w.min(h) < 1080 {
        return (2 * w, 2 * h);
    }
    (width.unwrap_or(w), height.unwrap_or(h))
}

impl Args {
    pub fn video_settings(&self) -> Result<VideoSettings> {
        let preset = (video_default("Width", 1124), video_default("Height", 854));
        let (width, height) = output_size(self.width, self.height, preset);

        ensure!(
            (64..=8192).contains(&width) && (64..=8192).contains(&height),
            "width and height must be between 64 and 8192"
        );
        if self.frame.is_none() {
            ensure!(
                width % 2 == 0 && height % 2 == 0,
                "MP4 dimensions must be even"
            );
        }
        ensure!((1..=240).contains(&self.fps), "fps must be 1–240");

        let mbps = self.bitrate.unwrap_or_else(|| {
            let base = f64::from(video_default("Encoder", 10_000)) / 1000.;
            let pixel_ratio = f64::from(width * height) / f64::from(preset.0 * preset.1);
            let fps_ratio = f64::from(self.fps) / f64::from(video_default("Framerate", 60));
            (base * pixel_ratio * fps_ratio).clamp(0.1, 500.)
        });
        ensure!((0.1..=500.).contains(&mbps), "bitrate must be 0.1–500 Mbps");

        Ok(VideoSettings {
            width,
            height,
            fps: self.fps,
            bitrate: (mbps * 1e6).round() as i32,
            encoder: self.encoder.resolve(self.max_mb.is_some()),
            size_limited: self.max_mb.is_some(),
            transfer: self.transfer,
        })
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.start.is_finite() && self.start >= 0.,
            "--start must be a finite, non-negative time in seconds"
        );
        ensure!(
            (0.0..=5.).contains(&self.sfx_volume),
            "--sfx-volume must be between 0 and 5"
        );
        Ok(())
    }
}
