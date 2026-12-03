use super::{Clip, Playback};
#[cfg(target_os = "macos")]
use crate::cli::Encoder;
use crate::{
    audio::Track,
    cancel, mux,
    video::{SoftwareEncoder, Video},
};
#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::Result;
use indicatif::ProgressBar;
use std::{path::Path, sync::mpsc, thread};

impl Playback<'_> {
    /// The render thread owns the GPU context. Audio preparation and muxing share the caller,
    /// so a bounded packet queue also works with a single Rayon worker.
    pub(super) fn movie<A: AsRef<[Track]>>(
        &self,
        clip: &Clip,
        path: &Path,
        progress: &ProgressBar,
        audio: impl FnOnce() -> Result<A>,
    ) -> Result<u64> {
        cancel::check()?;
        #[cfg(target_os = "macos")]
        if matches!(self.settings.encoder, Encoder::Hardware | Encoder::Auto) {
            return self.hardware_movie(clip, path, progress, audio);
        }

        // Overlap the first few seconds of video with audio preparation. Cap the
        // packet count using the nominal bitrate, even for very large full-quality frames.
        let fps = self.settings.fps as usize;
        let capacity =
            (32 * 1024 * 1024 * 8 * fps / self.settings.bitrate as usize).clamp(1, 6 * fps);
        let (send, receive) = mpsc::sync_channel(capacity.min(clip.frames));
        let (encoder, format) = SoftwareEncoder::open(self.settings, send)?;
        thread::scope(|scope| {
            let render = scope.spawn(move || {
                cancel::worker(|| {
                    let video = Video::new(path, self.settings, self.skin, Some(encoder))?;
                    self.render(clip, video, progress)
                })
            });

            let written = cancel::worker(|| {
                let audio = audio()?;
                mux::write(
                    path,
                    format,
                    receive.iter().map(Ok),
                    audio.as_ref(),
                    clip.frames,
                )
            });
            // Wake a producer blocked on the full queue if audio or the muxer failed.
            drop(receive);
            let ((), bytes) =
                cancel::results(render.join().expect("render thread panicked"), written)?;
            Ok(bytes)
        })
    }

    #[cfg(target_os = "macos")]
    fn hardware_movie<A: AsRef<[Track]>>(
        &self,
        clip: &Clip,
        path: &Path,
        progress: &ProgressBar,
        audio: impl FnOnce() -> Result<A>,
    ) -> Result<u64> {
        let temporary = tempfile::tempdir_in(path.parent().context("missing staging directory")?)?;
        let intermediate = temporary.path().join("video.mp4");
        let audio = thread::scope(|scope| {
            let render = scope.spawn(|| {
                cancel::worker(|| {
                    let video = Video::new(&intermediate, self.settings, self.skin, None)?;
                    self.render(clip, video, progress)
                })
            });
            let tracks = cancel::worker(audio);
            let ((), tracks) =
                cancel::results(render.join().expect("render thread panicked"), tracks)?;
            Ok::<_, anyhow::Error>(tracks)
        })?;
        progress.set_message("Muxing");
        mux::from_file(&intermediate, audio.as_ref(), path, clip.frames)
    }
}
