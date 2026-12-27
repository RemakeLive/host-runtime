use crate::{
    http,
    native::{DesktopWindow, ViewConfig, WebView},
    PageLoad, Rect, Result,
};
use std::{borrow::Cow, path::PathBuf, rc::Rc};
pub type PageLoadEvent = PageLoad;
pub enum NewWindowResponse {
    Deny,
}
pub struct WebContext {
    data: Option<PathBuf>,
}
impl WebContext {
    pub fn new(data: Option<PathBuf>) -> Self {
        Self { data }
    }
}
/// Application-facing builder for the native platform engines. Any unsupported
/// capability fails closed rather than falling back to another implementation.
pub struct WebViewBuilder<'a> {
    config: ViewConfig,
    _context: std::marker::PhantomData<&'a mut WebContext>,
}
impl Default for WebViewBuilder<'_> {
    fn default() -> Self {
        Self::new()
    }
}
impl<'a> WebViewBuilder<'a> {
    pub fn new() -> Self {
        Self {
            config: ViewConfig::new(""),
            _context: std::marker::PhantomData,
        }
    }
    pub fn new_with_web_context(context: &'a mut WebContext) -> Self {
        let mut builder = Self::new();
        builder.config.data_dir = context.data.clone();
        builder
    }
    pub fn with_url(mut self, url: &str) -> Self {
        self.config.url = url.to_owned();
        self
    }
    pub fn with_devtools(mut self, value: bool) -> Self {
        self.config.devtools = value;
        self
    }
    pub fn with_focused(mut self, value: bool) -> Self {
        self.config.focused = value;
        self
    }
    pub fn with_autoplay(mut self, value: bool) -> Self {
        self.config.autoplay = value;
        self
    }
    /// Compatibility semantics: WebView2's document-created script API
    /// executes in every frame, unchanged, as the previous Windows API did.
    /// GTK and AppKit inject in the top frame. Privileged callers should
    /// explicitly use with_owner_initialization_script on every platform.
    pub fn with_initialization_script(self, script: impl Into<String>) -> Self {
        #[cfg(windows)]
        {
            self.with_global_initialization_script(script)
        }
        #[cfg(not(windows))]
        {
            self.with_owner_initialization_script(script)
        }
    }
    pub fn with_owner_initialization_script(mut self, script: impl Into<String>) -> Self {
        self.config.scripts.push((script.into(), true));
        self
    }
    /// Platform-native global script semantics, including top-level lexical declarations.
    /// Runs in all frames. For owner-only scripts use with_owner_initialization_script.
    pub fn with_global_initialization_script(mut self, script: impl Into<String>) -> Self {
        self.config.scripts.push((script.into(), false));
        self
    }
    pub fn with_navigation_handler(mut self, handler: impl Fn(String) -> bool + 'static) -> Self {
        self.config = self
            .config
            .allow_navigation(move |url| handler(url.to_owned()));
        if self.config.message.is_some() {
            self.config.message_admission = self.config.navigation.clone();
        }
        self
    }
    pub fn with_on_page_load_handler(
        mut self,
        handler: impl Fn(PageLoadEvent, String) + 'static,
    ) -> Self {
        self.config = self
            .config
            .on_page_load(move |event, url| handler(event, url.to_owned()));
        self
    }
    pub fn with_new_window_req_handler(
        mut self,
        handler: impl Fn(String, ()) -> NewWindowResponse + 'static,
    ) -> Self {
        self.config.popup = Some(Rc::new(move |url| {
            let NewWindowResponse::Deny = handler(url, ());
        }));
        self
    }
    pub fn with_download_started_handler(
        mut self,
        handler: impl Fn(String, &mut PathBuf) -> bool + 'static,
    ) -> Self {
        self.config.download = Some(Rc::new(handler));
        self
    }
    pub fn with_ipc_handler(mut self, handler: impl Fn(http::Request<String>) + 'static) -> Self {
        self.config.message_admission = self.config.navigation.clone();
        self.config.message = Some(Rc::new(handler));
        self
    }
    pub fn with_custom_protocol(
        mut self,
        scheme: String,
        handler: impl Fn(&str, http::Request<Vec<u8>>) -> http::Response<Cow<'static, [u8]>> + 'static,
    ) -> Self {
        if !crate::native::valid_scheme(&scheme) || self.config.protocols.contains_key(&scheme) {
            self.config.invalid = true
        } else {
            self.config
                .protocols
                .insert(scheme, Rc::new(move |request| handler("", request)));
        }
        self
    }
    pub fn with_bounds(mut self, bounds: Rect) -> Self {
        self.config.bounds = Some(bounds);
        self
    }
    pub fn with_data_directory(mut self, dir: PathBuf) -> Self {
        self.config.data_dir = Some(dir);
        self
    }
    pub fn build_as_child(self, window: &DesktopWindow) -> Result<WebView> {
        WebView::new(window, self.config)
    }
    #[cfg(target_os = "linux")]
    pub fn build_gtk(self, container: &impl gtk::prelude::IsA<gtk::Container>) -> Result<WebView> {
        WebView::in_container(container, self.config)
    }
}
pub fn child(builder: WebViewBuilder<'_>, window: &DesktopWindow) -> Result<WebView> {
    builder.build_as_child(window)
}
#[cfg(target_os = "linux")]
pub fn gtk(
    builder: WebViewBuilder<'_>,
    container: &impl gtk::prelude::IsA<gtk::Container>,
) -> Result<WebView> {
    builder.build_gtk(container)
}
pub fn bridge<'a>(
    builder: WebViewBuilder<'a>,
    receive: impl Fn(&str) + 'static,
) -> WebViewBuilder<'a> {
    request_bridge(builder, move |request| receive(request.body()))
}
pub fn request_bridge<'a>(
    builder: WebViewBuilder<'a>,
    receive: impl Fn(http::Request<String>) + 'static,
) -> WebViewBuilder<'a> {
    builder.with_ipc_handler(receive)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popup_handler_is_preserved_while_creation_remains_denied() {
        let received = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = received.clone();
        let builder = WebViewBuilder::new().with_new_window_req_handler(move |url, _| {
            seen.borrow_mut().push(url);
            NewWindowResponse::Deny
        });
        builder.config.popup.unwrap()("https://example.test/".into());
        assert_eq!(&*received.borrow(), &["https://example.test/"]);
    }

    #[test]
    fn ipc_admission_follows_last_navigation_policy() {
        use std::cell::Cell;
        let count = Rc::new(Cell::new(0));
        let seen = count.clone();
        let mut builder = WebViewBuilder::new()
            .with_url("https://allowed.test/")
            .with_ipc_handler(move |_| seen.set(seen.get() + 1))
            .with_navigation_handler(|url| url == "https://allowed.test/")
            .with_navigation_handler(|url| {
                url == "https://allowed.test/" || url == "https://new.test/"
            });
        builder.config.prepare().unwrap();
        let msg = format!("{}test", builder.config.bridge_token);
        crate::native::deliver_message(&builder.config, "https://new.test/", msg.clone());
        crate::native::deliver_message(&builder.config, "https://other.test/", msg);
        assert_eq!(count.get(), 1);
    }
}
