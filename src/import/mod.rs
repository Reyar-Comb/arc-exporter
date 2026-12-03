mod fsb;
mod sound;
mod unity;

use crate::assets;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const MARKER: &str = ".arc-exporter-pack-v1";

#[derive(clap::Args)]
pub(crate) struct Import {
    /// Path to the installed Arcade-One application
    #[arg(long, default_value = "/Applications/Arcade-One.app")]
    app: PathBuf,

    /// Asset directory (defaults to ARC_EXPORTER_ASSETS or the user's Application Support folder)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

impl Import {
    pub fn run(self) -> Result<()> {
        let data = self.app.join("Contents/Resources/Data");
        ensure!(
            data.join("data.unity3d").is_file(),
            "Arcade-One data missing at {}. Set --app to your Arcade-One.app.",
            self.app.display()
        );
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
        let player = self.app.join("Contents/Frameworks/UnityPlayer.dylib");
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
