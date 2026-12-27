//! Direct platform WebView and window runtime.
#![deny(unsafe_code)]
mod builder;
pub mod native;
pub use builder::*;
pub mod windowing;
pub use native::{http, PageLoad, Result, ViewConfig, WebView};
pub mod dpi {
    pub use crate::windowing::dpi::*;
}
#[cfg(target_os = "linux")]
pub use gtk as gtk3;

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub position: dpi::PhysicalPosition<i32>,
    pub size: dpi::PhysicalSize<u32>,
}
