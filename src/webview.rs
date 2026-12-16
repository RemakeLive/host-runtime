//! Wry embedding on the UI thread. Navigation and origin policy stay with the caller.
use wry::{WebView, WebViewBuilder};
pub fn child<'a, W: raw_window_handle::HasWindowHandle>(
    builder: WebViewBuilder<'a>,
    window: &'a W,
) -> wry::Result<WebView> {
    builder.build_as_child(window)
}
#[cfg(target_os = "linux")]
pub fn gtk<'a, W: gtk::prelude::IsA<gtk::Container>>(
    builder: WebViewBuilder<'a>,
    container: &'a W,
) -> wry::Result<WebView> {
    use wry::WebViewBuilderExtUnix;
    builder.build_gtk(container)
}
pub fn bridge(builder: WebViewBuilder<'_>, receive: impl Fn(&str) + 'static) -> WebViewBuilder<'_> {
    builder.with_ipc_handler(move |request| receive(request.body()))
}
