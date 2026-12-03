mod software;
pub(crate) use software::SoftwareEncoder;

use crate::{
    cli::{Encoder, Transfer},
    skin::Skin,
};
use anyhow::{Context, Result, anyhow};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
    ptr::NonNull,
};

#[repr(u32)]
#[derive(Clone, Copy)]
pub enum Material {
    Sprite,
    Runway,
    TapJudge,
    HoldJudge,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    pub xy: [f32; 2],
    pub uv: [f32; 2],
    pub color: [u8; 4],
    pub depth: f32,
    pub uv_step: [f32; 2],
    pub blend: f32,
    pub material: Material,
}

const _: () = assert!(std::mem::size_of::<Vertex>() == 40);
#[derive(Clone, Copy)]
pub struct VideoSettings {
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub bitrate: i32,
    pub encoder: Encoder,
    pub size_limited: bool,
    pub transfer: Transfer,
}

type FrameConsumer = unsafe extern "C" fn(*mut c_void, *const u8, i32, i64) -> bool;

#[repr(C)]
struct TextureData {
    pixels: *const u8,
    width: i32,
    height: i32,
}

impl From<&image::RgbaImage> for TextureData {
    fn from(image: &image::RgbaImage) -> Self {
        Self {
            pixels: image.as_ptr(),
            width: image.width() as i32,
            height: image.height() as i32,
        }
    }
}

#[repr(C)]
struct SceneAssets {
    atlas: TextureData,
    track: TextureData,
    shader: *const u8,
    shader_len: usize,
}

impl From<&Skin> for SceneAssets {
    fn from(skin: &Skin) -> Self {
        let shader = include_bytes!("../../native/playfield.metal");
        Self {
            atlas: (&skin.pixels).into(),
            track: (&skin.track).into(),
            shader: shader.as_ptr(),
            shader_len: shader.len(),
        }
    }
}

unsafe extern "C" {
    fn VTIsHardwareDecodeSupported(codec_type: u32) -> u8;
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
        bgra: *mut u8,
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
    unsafe { VTIsHardwareDecodeSupported(u32::from_be_bytes(*b"av01")) != 0 }
}

pub struct Video {
    native: NonNull<c_void>,
    software: Option<SoftwareEncoder>,
}

fn message(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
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

    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(pixels)
}

impl Video {
    pub fn new(
        path: &Path,
        settings: VideoSettings,
        skin: &Skin,
        software: Option<SoftwareEncoder>,
    ) -> Result<Self> {
        let callback = software
            .as_ref()
            .map(|_| software::consume as FrameConsumer);
        let path = CString::new(path.as_os_str().as_encoded_bytes())?;
        let mut err = [0; 1024];
        let assets = SceneAssets::from(skin);
        let ptr = unsafe {
            video_open(
                path.as_ptr(),
                settings.width,
                settings.height,
                settings.fps,
                settings.bitrate,
                matches!(settings.transfer, Transfer::Bt709),
                &assets,
                callback,
                err.as_mut_ptr(),
            )
        };

        Ok(Self {
            native: NonNull::new(ptr).with_context(|| message(&err))?,
            software,
        })
    }

    // Native code borrows the encoder only for the duration of the synchronous callback.
    fn context(&mut self) -> *mut c_void {
        self.software
            .as_mut()
            .map_or(std::ptr::null_mut(), std::ptr::from_mut)
            .cast()
    }

    fn error(&mut self, native: &[c_char]) -> anyhow::Error {
        self.software
            .as_mut()
            .and_then(|s| s.error.take())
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
        if let Some(encoder) = self.software.as_mut() {
            encoder.finish()?;
        }
        Ok(())
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        unsafe { video_close(self.native.as_ptr()) }
    }
}
