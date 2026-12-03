use crate::assets;
use anyhow::{Context, Result, ensure};
use std::{env, os::unix::process::CommandExt, path::PathBuf, process::Command};

#[derive(clap::Args)]
pub(crate) struct Import {
    /// Path to the installed Arcade-One application
    #[arg(long, default_value = "/Applications/Arcade-One.app")]
    app: PathBuf,

    /// Asset directory (defaults to ARC_EXPORTER_ASSETS or the user's Application Support folder)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

fn executable(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .chain(["/opt/homebrew/bin".into(), "/usr/local/bin".into()])
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())
}

fn uv() -> Result<PathBuf> {
    if let Some(path) = executable("uv") {
        return Ok(path);
    }

    let brew = executable("brew").context("install uv to run the asset importer")?;
    let status = Command::new(brew).args(["install", "uv"]).status()?;
    ensure!(status.success(), "Homebrew could not install uv");
    executable("uv").context("uv was installed but could not be found")
}

impl Import {
    pub fn run(self) -> Result<()> {
        ensure!(
            self.app
                .join("Contents/Resources/Data/data.unity3d")
                .is_file(),
            "Arcade-One data missing at {}. Set --app to your Arcade-One.app.",
            self.app.display()
        );
        let output = match self.output {
            Some(path) => path,
            None => assets::directory()?,
        };

        // Hand the process to the importer so signals and its exit status reach the caller.
        let error = Command::new(uv()?)
            .args([
                "run",
                "--quiet",
                "--no-project",
                "--python",
                ">=3.10,<3.14",
                "--with",
                "UnityPy==1.25.4",
            ])
            .args(["python", "-I", "-c", include_str!("import.py")])
            .arg(self.app)
            .arg(output)
            .exec();
        Err(error).context("starting the asset importer with uv")
    }
}
