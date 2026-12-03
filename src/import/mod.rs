mod fsb;
mod sound;
mod unity;

use crate::assets;
use anyhow::{Context, Result, ensure};
#[cfg(target_os = "macos")]
use std::{ffi::CString, os::unix::ffi::OsStrExt};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MARKER: &str = ".arc-exporter-pack-v1";

#[derive(clap::Args)]
pub(crate) struct Import {
    /// Path to the installed Arcade-One application
    #[cfg_attr(
        target_os = "macos",
        arg(long, default_value = "/Applications/Arcade-One.app")
    )]
    #[cfg_attr(windows, arg(long))]
    app: PathBuf,

    /// Asset directory (defaults to ARC_EXPORTER_ASSETS or the user's app data folder)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

fn resolve_bundle(app: &Path) -> Result<(PathBuf, PathBuf)> {
    #[cfg(target_os = "macos")]
    {
        let data = app.join("Contents/Resources/Data");
        ensure!(
            data.join("data.unity3d").is_file(),
            "Arcade-One data missing at {}. Set --app to your Arcade-One.app.",
            app.display()
        );
        Ok((data, app.join("Contents/Frameworks/UnityPlayer.dylib")))
    }
    #[cfg(windows)]
    {
        for (data, player) in [
            (app.join("Arcade-One_Data"), app.join("UnityPlayer.dll")),
            (app.join("Arcade_Data"), app.join("UnityPlayer.dll")),
            (
                app.to_path_buf(),
                app.parent().unwrap_or(app).join("UnityPlayer.dll"),
            ),
        ] {
            if data.join("data.unity3d").is_file() {
                return Ok((data, player));
            }
        }
        anyhow::bail!(
            "Arcade-One data missing at {}. Set --app to your Arcade-One directory.",
            app.display()
        )
    }
}

impl Import {
    pub fn run(self) -> Result<()> {
        let (data, player) = resolve_bundle(&self.app)?;
        let output = std::path::absolute(match self.output {
            Some(path) => path,
            None => assets::directory()?,
        })?;
        let parent = output
            .parent()
            .context("choose an asset directory below the filesystem root")?;
        fs::create_dir_all(parent)?;
        let scratch = tempfile::Builder::new()
            .prefix(".arc-import-")
            .tempdir_in(parent)?;
        let pack = scratch.path().join("pack");
        for group in ["skin", "fonts", "audio"] {
            fs::create_dir_all(pack.join(group))?;
        }

        let cues = unity::extract(&data, &pack)?;
        sound::import(&data, &player, cues, &pack.join("audio"))?;
        crate::cancel::check()?;
        fs::File::create(pack.join(MARKER))?;
        publish(&pack, &output, parent)?;
        println!(
            "Imported {} textures, {} fonts and 3 sounds to {}",
            unity::TEXTURES.len(),
            unity::FONTS.len(),
            output.display()
        );
        Ok(())
    }
}

fn check_contents(installed: &Path, replacement: &Path) -> Result<()> {
    for entry in fs::read_dir(installed)? {
        let entry = entry?;
        let next = replacement.join(entry.file_name());
        let kind = entry.file_type()?;
        ensure!(
            (kind.is_file() && next.is_file()) || (kind.is_dir() && next.is_dir()),
            "extra file in asset directory: {}",
            entry.path().display()
        );
        if kind.is_dir() {
            check_contents(&entry.path(), &next)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn publish(pack: &Path, output: &Path, parent: &Path) -> Result<()> {
    let lock = fs::File::open(parent)?;
    lock.lock()?;

    let metadata = match output.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(fs::rename(pack, output)?),
        Err(e) => return Err(e.into()),
    };

    ensure!(
        metadata.is_dir(),
        "{} must be a directory",
        output.display()
    );
    if fs::read_dir(output)?.next().transpose()?.is_some() {
        ensure!(
            output.join(MARKER).is_file(),
            "{} contains other files. Choose an empty --output directory.",
            output.display()
        );
        check_contents(output, pack)?;
        let src = CString::new(pack.as_os_str().as_bytes())?;
        let dst = CString::new(output.as_os_str().as_bytes())?;
        // Both directories are on the same volume; keep the old pack usable until the swap.
        if unsafe { libc::renamex_np(src.as_ptr(), dst.as_ptr(), libc::RENAME_SWAP) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        return Ok(());
    }
    Ok(fs::rename(pack, output)?)
}

#[cfg(windows)]
fn publish(pack: &Path, output: &Path, parent: &Path) -> Result<()> {
    let lock_path = parent.join(".arc-import.lock");
    let lock = fs::File::create(&lock_path)?;
    lock.lock()?;

    let metadata = match output.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(fs::rename(pack, output)?),
        Err(e) => return Err(e.into()),
    };

    ensure!(
        metadata.is_dir(),
        "{} must be a directory",
        output.display()
    );
    if fs::read_dir(output)?.next().transpose()?.is_some() {
        ensure!(
            output.join(MARKER).is_file(),
            "{} contains other files. Choose an empty --output directory.",
            output.display()
        );
        check_contents(output, pack)?;
        let backup = parent.join(format!(".arc-assets-old-{}", std::process::id()));
        if backup.exists() {
            fs::remove_dir_all(&backup)?;
        }
        fs::rename(output, &backup)?;
        if let Err(err) = fs::rename(pack, output) {
            let _ = fs::rename(&backup, output);
            return Err(err.into());
        }
        let _ = fs::remove_dir_all(&backup);
        return Ok(());
    }
    fs::remove_dir(output)?;
    Ok(fs::rename(pack, output)?)
}
