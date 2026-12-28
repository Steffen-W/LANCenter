#![allow(dead_code)]

#[cfg(not(target_os = "android"))]
use std::sync::mpsc;

#[derive(Default)]
pub(crate) struct DroppedFiles {
    pub paths: Vec<std::path::PathBuf>,
    /// LANCenter: nur noch im Browser gefüllt, siehe README.md.
    pub bytes: Vec<Vec<u8>>,
}

/// LANCenter: Pfade aus dem, was ein Dateimanager unter Linux beim Ablegen schickt: eine
/// `text/uri-list` (RFC 2483) oder ein absoluter Pfad je Zeile.
#[cfg(target_os = "linux")]
pub(crate) fn dropped_paths(text: &[u8]) -> Vec<std::path::PathBuf> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    text.split(|&byte| byte == b'\n' || byte == b'\r' || byte == 0)
        .filter_map(|line| match line.strip_prefix(b"file://") {
            // Zwischen `file://` und dem Pfad darf ein Rechnername stehen.
            Some(uri) => {
                let start = uri.iter().position(|&byte| byte == b'/')?;
                Some(percent_decoded(&uri[start..]))
            }
            None => (line.first() == Some(&b'/')).then(|| line.to_vec()),
        })
        .map(|path| OsString::from_vec(path).into())
        .collect()
}

#[cfg(target_os = "linux")]
fn percent_decoded(text: &[u8]) -> Vec<u8> {
    let digit = |index: usize| (*text.get(index)? as char).to_digit(16);
    let mut decoded = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        match (text[index], digit(index + 1), digit(index + 2)) {
            (b'%', Some(high), Some(low)) => {
                decoded.push((high * 16 + low) as u8);
                index += 3;
            }
            (byte, ..) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    decoded
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::dropped_paths;

    #[test]
    fn dropped_text_becomes_paths() {
        let uris = b"# Kommentar\r\nfile:///tmp/a%20b\r\nfile://rechner/tmp/%C3%A4%zz\r\nhttp://x/y\r\n";
        assert_eq!(dropped_paths(uris), ["/tmp/a b", "/tmp/ä%zz"].map(std::path::PathBuf::from));
        assert_eq!(dropped_paths(b"/tmp/x y\n"), [std::path::PathBuf::from("/tmp/x y")]);
        assert!(dropped_paths(b"nur Text\0").is_empty());
    }
}
pub(crate) struct NativeDisplayData {
    pub screen_width: i32,
    pub screen_height: i32,
    pub screen_position: (u32, u32),
    pub dpi_scale: f32,
    pub high_dpi: bool,
    pub quit_requested: bool,
    pub quit_ordered: bool,
    #[cfg(target_os = "android")]
    pub native_requests: Box<dyn Fn(Request) + Send>,
    #[cfg(not(target_os = "android"))]
    pub native_requests: mpsc::Sender<Request>,
    pub clipboard: Box<dyn Clipboard>,
    pub dropped_files: DroppedFiles,
    pub blocking_event_loop: bool,

    #[cfg(target_vendor = "apple")]
    pub view: crate::native::apple::frameworks::ObjcId,
    #[cfg(target_os = "ios")]
    pub view_ctrl: crate::native::apple::frameworks::ObjcId,
    #[cfg(target_vendor = "apple")]
    pub gfx_api: crate::conf::AppleGfxApi,
}
#[cfg(target_vendor = "apple")]
unsafe impl Send for NativeDisplayData {}
#[cfg(target_vendor = "apple")]
unsafe impl Sync for NativeDisplayData {}

impl NativeDisplayData {
    pub fn new(
        screen_width: i32,
        screen_height: i32,
        #[cfg(target_os = "android")] native_requests: Box<dyn Fn(Request) + Send>,
        #[cfg(not(target_os = "android"))] native_requests: mpsc::Sender<Request>,
        clipboard: Box<dyn Clipboard>,
    ) -> NativeDisplayData {
        NativeDisplayData {
            screen_width,
            screen_height,
            screen_position: (0, 0),
            dpi_scale: 1.,
            high_dpi: false,
            quit_requested: false,
            quit_ordered: false,
            native_requests,
            clipboard,
            dropped_files: Default::default(),
            blocking_event_loop: false,
            #[cfg(target_vendor = "apple")]
            gfx_api: crate::conf::AppleGfxApi::OpenGl,
            #[cfg(target_vendor = "apple")]
            view: std::ptr::null_mut(),
            #[cfg(target_os = "ios")]
            view_ctrl: std::ptr::null_mut(),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Request {
    ScheduleUpdate,
    SetCursorGrab(bool),
    ShowMouse(bool),
    SetMouseCursor(crate::CursorIcon),
    SetWindowSize { new_width: u32, new_height: u32 },
    SetWindowPosition { new_x: u32, new_y: u32 },
    SetFullscreen(bool),
    ShowKeyboard(bool),
    SetImePosition { x: i32, y: i32 },
    SetImeEnabled(bool),
}

pub trait Clipboard: Send + Sync {
    fn get(&mut self) -> Option<String>;
    fn set(&mut self, string: &str);
}

pub mod module;

#[cfg(target_os = "linux")]
pub mod linux_x11;

#[cfg(target_os = "linux")]
pub mod linux_wayland;

#[cfg(target_os = "android")]
pub mod android;

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "android")]
pub use android::*;

#[cfg(target_arch = "wasm32")]
pub mod wasm;

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod apple;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "ios")]
pub mod ios;

#[cfg(any(target_os = "android", target_os = "linux"))]
pub mod egl;

// there is no glGetProcAddr on webgl, so its impossible to make "gl" module work
// on macos.. well, there is, but way easier to just statically link to gl
#[cfg(not(target_arch = "wasm32"))]
pub mod gl;

#[cfg(target_arch = "wasm32")]
pub use wasm::webgl as gl;

pub mod query_stab;
