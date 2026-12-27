//! Platform-native adapters. The application owns lifecycle and authorization.
#![forbid(unsafe_code)]
#[cfg(target_os = "linux")]
pub mod tray;
