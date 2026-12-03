mod software;
pub(crate) use software::SoftwareEncoder;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

use crate::cli::{Encoder, Transfer};
use std::ffi::{CStr, c_char, c_void};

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

fn message(buf: &[c_char]) -> String {
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}
