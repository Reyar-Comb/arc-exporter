mod budget;
mod movie;
mod outputs;
use outputs::Destination;

use crate::{
    audio,
    cli::Args,
    progress,
    project::{self, Project},
    render::Scene,
    skin::Skin,
    video::{Video, VideoSettings},
};
use anyhow::{Context, Result, ensure};
use indicatif::ProgressBar;
use std::time::{Duration, Instant};

struct Clip {
    start: f64,
    length: f64,
    frames: usize,
    lead_in: f64,
    lead_out: f64,
}

impl Clip {
    fn new(args: &Args, total: f64) -> Result<Self> {
        ensure!(args.start < total, "--start is past the end ({total:.3}s)");

        let length = args.duration.unwrap_or(total - args.start);
        ensure!(
            length.is_finite() && length >= 1. / 48000.,
            "--duration must be finite and at least one audio sample (1/48000 s)"
        );

        let length = length.min(total - args.start);
        ensure!(length >= 1. / 48000., "clip is shorter than a sample");

        let full = args.start == 0. && args.duration.is_none() && !args.gameplay_only;
        let (lead_in, lead_out) = if full {
            (INTRO_SECONDS as f64, 4.2)
        } else {
            (0., 0.)
        };
        let video_length = lead_in + length + lead_out;
        let frames = ((video_length * args.fps as f64 - 1e-8).ceil() as usize).max(1);

        Ok(Self {
            start: args.start,
            length,
            frames,
            lead_in,
            lead_out,
        })
    }
}

struct Playback<'a> {
    project: &'a Project,
    total: f64,
    skin: &'a Skin,
    settings: VideoSettings,
    speed: f64,
}

const INTRO_SECONDS: i64 = 8;

impl Playback<'_> {
    fn chart_time(&self, song_time: f64) -> f64 {
        song_time * 1000. - f64::from(self.project.chart.offset)
    }

    fn scene_at(&self, start: f64) -> Result<Scene<'_>> {
        let fps = self.settings.fps;
        let aspect = self.settings.width as f32 / self.settings.height as f32;
        let mut scene = Scene::new(
            self.skin,
            aspect,
            self.project.base_bpm(),
            self.speed,
            project::preferences(),
        );

        // Camera tilt depends on previous ticks. Replay only its state, with the full movie's clock.
        let first = -INTRO_SECONDS * i64::from(fps);
        let times = (first..).map(|frame| frame as f64 / f64::from(fps));
        for time in times.take_while(|&time| time < start) {
            crate::cancel::check()?;
            scene.update_tilt(&self.project.chart, self.chart_time(time));
        }
        Ok(scene)
    }

    fn draw(&self, scene: &mut Scene<'_>, song_time: f64) {
        scene.draw(
            &self.project.chart,
            self.chart_time(song_time),
            song_time / self.total,
        );
    }

    fn snapshot(&self, time: Duration, dest: &Destination) -> Result<()> {
        ensure!(
            time.as_secs_f64() < self.total,
            "--frame must be before the end of the song ({:.3}s)",
            self.total
        );
        // Integer arithmetic keeps exact frame boundaries stable for millisecond inputs.
        let index = time.as_nanos() * self.settings.fps as u128 / 1_000_000_000;
        let song_time = index as f64 / f64::from(self.settings.fps);
        let mut scene = self.scene_at(song_time)?;
        self.draw(&mut scene, song_time);

        let image = crate::video::still(
            self.settings.width,
            self.settings.height,
            self.skin,
            &scene.vertices,
        )?;
        let output =
            dest.publish(|path| Ok(image.save_with_format(path, image::ImageFormat::Png)?))?;
        eprintln!(
            "{} · frame {index} · song {song_time:.6}s · {}×{} @ {}",
            output.display(),
            self.settings.width,
            self.settings.height,
            self.settings.fps
        );
        Ok(())
    }

    fn render(&self, clip: &Clip, mut video: Video, progress: &ProgressBar) -> Result<()> {
        let settings = self.settings;
        let mut scene = self.scene_at(clip.start - clip.lead_in)?;
        let intro_frames = (clip.lead_in * f64::from(settings.fps)).round() as i64;

        for i in 0..clip.frames {
            crate::cancel::check()?;

            let elapsed = i as f64 / settings.fps as f64;
            let song_time = clip.start + (i as i64 - intro_frames) as f64 / f64::from(settings.fps);
            self.draw(&mut scene, song_time);
            if clip.lead_in > 0. && elapsed < 4.9 {
                scene.opening(elapsed);
            }
            video.frame(&scene.vertices)?;

            progress.set_position((i + 1) as u64);
        }

        progress.set_message("Encoding");
        video.finish()
    }
}

pub fn run(args: Args) -> Result<()> {
    let clock = Instant::now();
    args.validate()?;
    let settings = args.video_settings()?;
    let p = Project::open(&args)?;

    let dest = Destination::create(&args, &p.dir)?;
    let speed = project::note_speed(&args)?;

    let hud_scale = (settings.width as f32 / 1920.).min(settings.height as f32 / 1080.);
    let (skin, duration) = rayon::join(
        || p.skin(args.skin.as_deref(), hud_scale),
        || audio::duration(&p.music),
    );

    let total = duration.with_context(|| format!("reading {}", p.music.display()))?;
    let skin = skin?;

    let playback = Playback {
        project: &p,
        total,
        skin: &skin,
        settings,
        speed,
    };

    if let Some(time) = args.frame {
        return playback.snapshot(time, &dest);
    }

    let clip = Clip::new(&args, total)?;
    let mix = audio::Mix {
        chart: &p.chart,
        dir: &p.dir,
        app: args.one_app.as_deref(),
        music: &p.music,
        start: clip.start,
        len: clip.length,
        gain: args.sfx_volume,
        hitsounds_first: args.hitsounds,
        lead_in: clip.lead_in,
        lead_out: clip.lead_out,
    };

    eprintln!(
        "{} · {}×{} @ {} · {:.3}s · {} frames · speed {:.2} · {}",
        p.aff.display(),
        settings.width,
        settings.height,
        args.fps,
        clip.length + clip.lead_in + clip.lead_out,
        clip.frames,
        speed,
        settings.encoder.label()
    );
    let progress = progress::frames(clip.frames)?;
    let output = match args.max_mb {
        Some(limit) => playback.export_limited(&clip, mix, &dest, &progress, limit),
        None => dest.publish(|path| {
            playback.movie(&clip, path, &progress, || mix.encode())?;
            Ok(())
        }),
    }
    .inspect_err(|_| progress.abandon_with_message("Failed"))?;

    progress.finish_with_message("Done");
    if !progress.is_hidden() {
        eprintln!();
    }

    let elapsed = clock.elapsed().as_secs_f64();

    eprintln!(
        "{} · {:.2}s wall · {:.1} frames/s · {:.2}× realtime",
        output.display(),
        elapsed,
        clip.frames as f64 / elapsed,
        (clip.length + clip.lead_in + clip.lead_out) / elapsed
    );
    Ok(())
}
