//! Wry embedding on the UI thread. Navigation and origin policy stay with the caller.
#![deny(unsafe_code)]
#[cfg(feature = "native")]
pub mod native;
#[cfg(target_os = "linux")]
pub use gtk as gtk3;
#[cfg(feature = "legacy-wry")]
pub use wry;
#[cfg(feature = "legacy-wry")]
use wry::{WebView, WebViewBuilder};
#[cfg(feature = "legacy-wry")]
pub fn child<'a, W: raw_window_handle::HasWindowHandle>(
    builder: WebViewBuilder<'a>,
    window: &'a W,
) -> wry::Result<WebView> {
    builder.build_as_child(window)
}
#[cfg(target_os = "linux")]
#[cfg(feature = "legacy-wry")]
pub fn gtk<'a, W: gtk::prelude::IsA<gtk::Container>>(
    builder: WebViewBuilder<'a>,
    container: &'a W,
) -> wry::Result<WebView> {
    use wry::WebViewBuilderExtUnix;
    builder.build_gtk(container)
}
#[cfg(feature = "legacy-wry")]
pub fn bridge(builder: WebViewBuilder<'_>, receive: impl Fn(&str) + 'static) -> WebViewBuilder<'_> {
    request_bridge(builder, move |request| receive(request.body()))
}

/// Exposes the request URI when available. Restrict frame navigation separately,
/// since a platform may attribute subframe messages to the main document.
#[cfg(feature = "legacy-wry")]
pub fn request_bridge(
    builder: WebViewBuilder<'_>,
    receive: impl Fn(wry::http::Request<String>) + 'static,
) -> WebViewBuilder<'_> {
    builder.with_ipc_handler(receive)
}
