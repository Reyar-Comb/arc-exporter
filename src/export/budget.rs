use super::{Clip, Destination, Playback};
use crate::audio::{Mix, Track};
use anyhow::{Result, bail, ensure};
use indicatif::ProgressBar;
use std::path::PathBuf;

struct FileBudget {
    total: u64,
    video: u64,
}

impl FileBudget {
    fn new(megabytes: u32, audio: &[Track], frames: usize) -> Result<Self> {
        let total = u64::from(megabytes) * 1_000_000;
        let packets = audio.iter().flat_map(|track| &track.packets);
        let audio_bytes: u64 = packets.map(|packet| packet.size() as u64).sum();

        // MP4 sample sizes, offsets and timing tables grow with the sample count.
        let overhead = crate::mux::index_reserve(frames, audio);
        let video = total.saturating_sub(audio_bytes + overhead);
        ensure!(
            video > 0,
            "{megabytes} MB cannot fit the audio ({:.2} MB) and MP4 sample tables",
            audio_bytes as f64 / 1e6
        );

        Ok(Self { total, video })
    }
}

impl Playback<'_> {
    pub(super) fn export_limited(
        &self,
        clip: &Clip,
        mix: Mix<'_>,
        destination: &Destination,
        progress: &ProgressBar,
        megabytes: u32,
    ) -> Result<PathBuf> {
        progress.set_message("Audio");
        let audio = mix.encode()?;
        let budget = FileBudget::new(megabytes, &audio, clip.frames)?;
        let seconds = clip.frames as f64 / f64::from(self.settings.fps);
        let mut rate =
            (0.985 * budget.video as f64 * 8. / seconds).min(f64::from(self.settings.bitrate));

        for attempt_index in 1..=3 {
            ensure!(
                rate >= 100_000.,
                "too little space for video after audio and MP4 overhead"
            );
            eprintln!(
                "Size limit {megabytes} MB · video {:.3} Mbps · pass {attempt_index}",
                rate / 1e6
            );
            let mut settings = self.settings;
            settings.bitrate = rate as i32;
            let playback = Self { settings, ..*self };
            let staged = destination.stage()?;
            progress.reset();
            progress.set_message("Rendering");
            let video_bytes = playback.movie(clip, staged.path(), progress, || Ok(&audio))?;
            let size = staged.as_file().metadata()?.len();

            if size <= budget.total {
                return destination.commit(staged);
            }

            let excess = size - budget.total;
            rate *= 0.97 * video_bytes.saturating_sub(excess) as f64 / video_bytes as f64;
        }
        bail!("the video encoder could not meet the {megabytes} MB limit")
    }
}
