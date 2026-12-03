use super::{
    FrameConsumer, SceneAssets, SoftwareEncoder, TextureData, Vertex, VideoSettings, message,
    software,
};
use crate::{cli::Transfer, skin::Skin};
use anyhow::{Context, Result, anyhow};
use std::{
    ffi::{c_char, c_void},
    path::Path,
    ptr::NonNull,
};

impl From<&Skin> for SceneAssets {
    fn from(skin: &Skin) -> Self {
        let shader = include_bytes!("../../native/playfield.hlsl");
        Self {
            atlas: TextureData::from(&skin.pixels),
            track: TextureData::from(&skin.track),
            shader: shader.as_ptr(),
            shader_len: shader.len(),
        }
    }
}

unsafe extern "C" {
    fn can_decode_av1() -> bool;
    fn video_open(
        path: *const c_char,
        w: i32,
        h: i32,
        fps: i32,
        bitrate: i32,
        rec709: bool,
        assets: *const SceneAssets,
        consume: Option<FrameConsumer>,
        e: *mut c_char,
    ) -> *mut c_void;
    fn render_still(
        width: i32,
        height: i32,
        assets: *const SceneAssets,
        vertices: *const Vertex,
        count: usize,
        bytes: usize,
        rgba: *mut u8,
        error: *mut c_char,
    ) -> bool;
    fn video_frame(
        handle: *mut c_void,
        context: *mut c_void,
        vertices: *const Vertex,
        n: usize,
        bytes: usize,
        e: *mut c_char,
    ) -> bool;
    fn video_finish(handle: *mut c_void, context: *mut c_void, e: *mut c_char) -> bool;
    fn video_close(handle: *mut c_void);
}

pub fn can_play_av1() -> bool {
    static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SUPPORTED.get_or_init(|| unsafe { can_decode_av1() })
}

pub struct Video {
    native: NonNull<c_void>,
    software: SoftwareEncoder,
}

pub fn still(
    width: i32,
    height: i32,
    skin: &Skin,
    vertices: &[Vertex],
) -> Result<image::RgbaImage> {
    let assets = SceneAssets::from(skin);
    let mut pixels = image::RgbaImage::new(width as u32, height as u32);
    let mut error = [0; 1024];
    let ok = unsafe {
        render_still(
            width,
            height,
            &assets,
            vertices.as_ptr(),
            vertices.len(),
            std::mem::size_of_val(vertices),
            pixels.as_mut_ptr(),
            error.as_mut_ptr(),
        )
    };
    anyhow::ensure!(ok, "{}", message(&error));
    Ok(pixels)
}

impl Video {
    pub fn new(
        _path: &Path,
        settings: VideoSettings,
        skin: &Skin,
        software: Option<SoftwareEncoder>,
    ) -> Result<Self> {
        let software = software.context("Windows video export requires an FFmpeg encoder")?;
        let mut err = [0; 1024];
        let assets = SceneAssets::from(skin);
        let ptr = unsafe {
            video_open(
                std::ptr::null(),
                settings.width,
                settings.height,
                settings.fps,
                settings.bitrate,
                matches!(settings.transfer, Transfer::Bt709),
                &assets,
                Some(software::consume as FrameConsumer),
                err.as_mut_ptr(),
            )
        };

        Ok(Self {
            native: NonNull::new(ptr).with_context(|| message(&err))?,
            software,
        })
    }

    fn context(&mut self) -> *mut c_void {
        std::ptr::from_mut(&mut self.software).cast()
    }

    fn error(&mut self, native: &[c_char]) -> anyhow::Error {
        self.software
            .error
            .take()
            .unwrap_or_else(|| anyhow!("{}", message(native)))
    }

    pub fn frame(&mut self, v: &[Vertex]) -> Result<()> {
        let mut e = [0; 1024];
        if !unsafe {
            video_frame(
                self.native.as_ptr(),
                self.context(),
                v.as_ptr(),
                v.len(),
                std::mem::size_of_val(v),
                e.as_mut_ptr(),
            )
        } {
            crate::cancel::check()?;
            return Err(self.error(&e));
        }
        Ok(())
    }

    pub fn finish(&mut self) -> Result<()> {
        let mut e = [0; 1024];
        if !unsafe { video_finish(self.native.as_ptr(), self.context(), e.as_mut_ptr()) } {
            crate::cancel::check()?;
            return Err(self.error(&e));
        }
        self.software.finish()
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe { video_close(self.native.as_ptr()) }
    }
}
