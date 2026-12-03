use anyhow::{Context, Result, ensure};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile, TempDir};

/// Publish a completed render under the next free name. Concurrent exports keep both files.
fn numbered(mut staged: NamedTempFile, directory: &Path, extension: &str) -> Result<PathBuf> {
    let mut version = 0u64;
    let suffix = format!(".{extension}");
    for entry in fs::read_dir(directory)? {
        let name = entry?.file_name();
        if let Some(n) = name
            .to_str()
            .and_then(|s| s.strip_prefix("arc-exp-v"))
            .and_then(|s| s.strip_suffix(&suffix))
            .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|s| s.parse::<u64>().ok())
        {
            version = version.max(n);
        }
    }

    loop {
        version = version.checked_add(1).context("version number exhausted")?;
        let path = directory.join(format!("arc-exp-v{version}{suffix}"));
        match staged.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => staged = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
}

pub(super) struct Destination {
    pub temporary: TempDir,
    directory: PathBuf,
    explicit: Option<PathBuf>,
    extension: &'static str,
    force: bool,
}

impl Destination {
    pub fn create(args: &crate::cli::Args, song: &Path) -> Result<Self> {
        let extension = if args.frame.is_some() { "png" } else { "mp4" };
        let directory = if let Some(output) = &args.output {
            ensure!(
                output
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case(extension)),
                "output must end in .{extension}"
            );
            ensure!(
                args.force || !output.exists(),
                "{} already exists (choose -o or pass --force)",
                output.display()
            );
            output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_owned()
        } else {
            song.join("Rendering")
        };

        fs::create_dir_all(&directory)?;
        Ok(Self {
            temporary: Builder::new()
                .prefix(".arc-export-")
                .tempdir_in(&directory)?,
            directory,
            extension,
            explicit: args.output.clone(),
            force: args.force,
        })
    }

    pub fn publish(&self, write: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
        let staged = self.stage()?;
        write(staged.path())?;
        self.commit(staged)
    }

    pub(super) fn stage(&self) -> Result<NamedTempFile> {
        Ok(Builder::new()
            .suffix(&format!(".{}", self.extension))
            .tempfile_in(self.temporary.path())?)
    }

    pub(super) fn commit(&self, staged: NamedTempFile) -> Result<PathBuf> {
        crate::cancel::check()?;
        match &self.explicit {
            Some(path) => {
                if self.force {
                    staged.persist(path)?;
                } else {
                    staged.persist_noclobber(path)?;
                }
                Ok(path.clone())
            }
            None => numbered(staged, &self.directory, self.extension),
        }
    }
}
