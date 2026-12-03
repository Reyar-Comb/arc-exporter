//! Textures, fonts and sound effects are imported once from a local Arcade-One installation.
use ab_glyph::FontArc;
use anyhow::{Context, Result, ensure};
use std::{env, fs, path::PathBuf};

pub(crate) fn directory() -> Result<PathBuf> {
    if let Some(root) = env::var_os("ARC_EXPORTER_ASSETS").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(root));
    }
    #[cfg(target_os = "macos")]
    {
        let home = env::var_os("HOME")
            .context("set ARC_EXPORTER_ASSETS to the imported asset directory")?;
        Ok(PathBuf::from(home).join("Library/Application Support/arc-exporter/assets"))
    }
    #[cfg(windows)]
    {
        let appdata = env::var_os("APPDATA")
            .context("set ARC_EXPORTER_ASSETS to the imported asset directory")?;
        Ok(PathBuf::from(appdata).join("arc-exporter").join("assets"))
    }
}

pub fn read(group: &str, name: &str) -> Result<Vec<u8>> {
    ensure!(
        std::path::Path::new(name).file_name() == Some(name.as_ref()),
        "invalid asset name {name}"
    );
    let path = directory()?.join(group).join(name);
    fs::read(&path).with_context(|| {
        format!(
            "reading {} (run arc-exporter import to import the Arcade-One assets)",
            path.display()
        )
    })
}

pub fn font(name: &str) -> Result<FontArc> {
    FontArc::try_from_vec(read("fonts", name)?).with_context(|| format!("loading font {name}"))
}
