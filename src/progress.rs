use anyhow::Result;
use indicatif::{ProgressBar, ProgressDrawTarget, ProgressState, ProgressStyle};
use std::fmt::Write;

pub fn frames(total: usize) -> Result<ProgressBar> {
    let style = ProgressStyle::with_template(
        "{msg:<9} {wide_bar:.cyan/blue} {percent:>3}%  {pos}/{len}  {fps} fps  ETA {eta_precise}",
    )?
    .progress_chars("━╸─")
    .with_key("fps", |state: &ProgressState, out: &mut dyn Write| {
        let _ = write!(out, "{:.0}", state.per_sec());
    });

    Ok(
        ProgressBar::with_draw_target(Some(total as u64), ProgressDrawTarget::stderr_with_hz(12))
            .with_style(style)
            .with_message("Rendering"),
    )
}
