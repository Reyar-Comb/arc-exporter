mod assets;
mod audio;
mod cancel;
mod chart;
mod cli;
mod export;
mod mux;
mod progress;
mod project;
mod render;
mod skin;
mod video;

use anyhow::Result;
use clap::Parser;

fn main() -> Result<()> {
    let args = cli::Args::parse();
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
