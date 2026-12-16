//! Application-independent host. Enable only the required transports.
//! Authentication and command authorization belong to the embedding application.
#![forbid(unsafe_code)]
pub mod events;
pub mod framing;
pub mod rpc;
pub use rpc::{Dispatch, Host, HostBuilder};
#[cfg(feature = "http")]
pub mod http;
#[cfg(feature = "ipc")]
pub mod ipc;
#[cfg(feature = "stdio")]
pub mod stdio;
#[cfg(feature = "testkit")]
pub mod testkit;
#[cfg(feature = "websocket")]
pub mod websocket;
#[cfg(feature = "webview")]
pub use remakelive_webview as webview;
