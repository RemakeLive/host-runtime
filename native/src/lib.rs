//! Platform-native adapters. The application owns lifecycle and authorization.
#![deny(unsafe_code)]
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub mod tray;
