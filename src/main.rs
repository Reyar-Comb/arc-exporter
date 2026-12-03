mod assets;
mod audio;
mod cancel;
mod chart;
mod cli;
mod export;
mod import;
mod mux;
mod progress;
mod project;
mod render;
mod skin;
mod video;

use anyhow::Result;
use clap::Parser;

fn main() -> Result<()> {
    let mut args = cli::Args::parse();
    if let Some(cli::Command::Import(import)) = args.command.take() {
        return import.run();
    }

    cancel::listen()?;
    ffmpeg_next::init()?;
    ffmpeg_next::log::set_level(ffmpeg_next::log::Level::Error);
    let result = export::run(args);
    if result.is_err() && cancel::interrupted() {
        eprintln!("Export interrupted");
        std::process::exit(130);
    }
    result
}
