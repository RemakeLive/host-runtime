//! First-party desktop host experiment: native window and web engine without
//! Winit or Wry. No untrusted content receives the application's bridge by
//! default. The application owns RPC admission and origin policy.
pub use http;
use std::{borrow::Cow, collections::BTreeMap, path::PathBuf, rc::Rc};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub type AssetResponse = http::Response<Cow<'static, [u8]>>;
type Protocol = Rc<dyn Fn(http::Request<Vec<u8>>) -> AssetResponse>;
type Navigation = Rc<dyn Fn(&str) -> bool>;
type Message = Rc<dyn Fn(http::Request<String>)>;
type Download = Rc<dyn Fn(String, &mut PathBuf) -> bool>;
type Load = Rc<dyn Fn(PageLoad, &str)>;
type Popup = Rc<dyn Fn(String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageLoad {
    Started,
    Finished,
}

/// An explicit HTTP(S) origin or application-owned custom scheme, with no
/// embedded credentials. This is a *default* admission rule, not a substitute
/// for the caller's allowlist or a frame capability.
fn valid_target(uri: &str) -> bool {
    let raw = uri.split_once('#').map_or(uri, |(head, _)| head);
    let Ok(uri) = raw.parse::<http::Uri>() else {
        return false;
    };
    uri.scheme_str()
        .is_some_and(|scheme| matches!(scheme, "http" | "https") || valid_scheme(scheme))
        && uri.authority().is_some_and(|a| !a.as_str().contains('@'))
}

pub struct ViewConfig {
    pub(crate) url: String,
    pub(crate) scripts: Vec<(String, bool)>,
    pub(crate) navigation: Navigation,
    pub(crate) message: Option<Message>,
    pub(crate) bridge_token: String,
    pub(crate) message_admission: Navigation,
    pub(crate) page_load: Option<Load>,
    pub(crate) popup: Option<Popup>,
    pub(crate) protocols: BTreeMap<String, Protocol>,
    pub(crate) devtools: bool,
    pub(crate) focused: bool,
    pub(crate) bounds: Option<crate::Rect>,
    pub(crate) download: Option<Download>,
    pub(crate) invalid: bool,
    pub(crate) autoplay: bool,
    pub(crate) data_dir: Option<PathBuf>,
}
impl ViewConfig {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            scripts: vec![],
            navigation: Rc::new(|_| false),
            message: None,
            bridge_token: String::new(),
            message_admission: Rc::new(|_| false),
            page_load: None,
            popup: None,
            protocols: BTreeMap::new(),
            devtools: false,
            focused: true,
            bounds: None,
            download: None,
            invalid: false,
            autoplay: false,
            data_dir: None,
        }
    }
    pub fn allow_navigation(mut self, allow: impl Fn(&str) -> bool + 'static) -> Self {
        self.navigation = Rc::new(move |url| valid_target(url) && allow(url));
        self
    }
    pub fn initialization_script(mut self, script: impl Into<String>) -> Self {
        self.scripts.push((script.into(), true));
        self
    }
    /// Global lexical scripts run in every document/frame, never put privileged capabilities here.
    pub fn global_initialization_script(mut self, script: impl Into<String>) -> Self {
        self.scripts.push((script.into(), false));
        self
    }
    pub fn on_message(
        mut self,
        allow: impl Fn(&str) -> bool + 'static,
        receive: impl Fn(http::Request<String>) + 'static,
    ) -> Self {
        self.message_admission = Rc::new(allow);
        self.message = Some(Rc::new(receive));
        self
    }
    pub fn on_page_load(mut self, callback: impl Fn(PageLoad, &str) + 'static) -> Self {
        self.page_load = Some(Rc::new(callback));
        self
    }
    pub fn protocol(
        mut self,
        scheme: &str,
        respond: impl Fn(http::Request<Vec<u8>>) -> AssetResponse + 'static,
    ) -> Result<Self> {
        // Never allow an app to intercept the browser's ambient network schemes.
        if !valid_scheme(scheme) || self.protocols.contains_key(scheme) {
            return Err("invalid or duplicate application scheme".into());
        }
        self.protocols.insert(scheme.to_owned(), Rc::new(respond));
        Ok(self)
    }
    pub fn devtools(mut self, enabled: bool) -> Self {
        self.devtools = enabled;
        self
    }
    pub fn autoplay(mut self, enabled: bool) -> Self {
        self.autoplay = enabled;
        self
    }
    pub fn data_directory(mut self, path: PathBuf) -> Self {
        self.data_dir = Some(path);
        self
    }
    // The native WebKit script-message signal does not identify the sender
    // frame. A random capability is captured only by the document-start top
    // frame bridge, not exposed as a property, and required at ingress.
    // Same-origin frames retain normal browser access to their parent.
    pub(crate) fn prepare(&mut self) -> Result<()> {
        self.check()?;
        if self.message.is_some() {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|e| format!("IPC entropy unavailable: {e}"))?;
            self.bridge_token = bytes.iter().map(|b| format!("{b:02x}")).collect();
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    fn bridge_script(&self, native: &str) -> String {
        format!(
            "if(window.top===window){{(()=>{{const send={native};const key='{}';Object.defineProperty(window,'ipc',{{value:Object.freeze({{postMessage:s=>send(key+String(s))}})}});}})();}}",
            self.bridge_token
        )
    }
    #[cfg(target_os = "linux")]
    fn linux_bridge_script(&self) -> String {
        // The document URL must be captured before page code can replace
        // location-dependent operations. The token binds the URL and payload.
        format!("if(window.top===window){{(()=>{{const send=window.webkit.messageHandlers.remakeHost.postMessage.bind(window.webkit.messageHandlers.remakeHost);const prefix='{}'+location.href+'\\n';const stringify=String;Object.defineProperty(window,'ipc',{{value:Object.freeze({{postMessage:s=>send(prefix+stringify(s))}})}});}})();}}", self.bridge_token)
    }
    fn check(&self) -> Result<()> {
        if self.invalid || !(self.navigation)(&self.url) {
            return Err("initial URL denied".into());
        }
        Ok(())
    }
}
pub(crate) fn valid_scheme(scheme: &str) -> bool {
    scheme.len() <= 48
        && (scheme.starts_with("remake-") || scheme.starts_with("tiktools"))
        && scheme
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
pub(crate) fn denied() -> AssetResponse {
    http::Response::builder()
        .status(403)
        .header("content-type", "text/plain")
        .body(Cow::Borrowed(b"Forbidden" as &[u8]))
        .expect("static response")
}
pub(crate) fn deliver_message(config: &ViewConfig, source: &str, message: String) {
    let Some(message) = message.strip_prefix(&config.bridge_token) else {
        return;
    };
    if config.bridge_token.is_empty()
        || message.len() > 8 * 1024 * 1024 + 64 * 1024 + 128
        || !(config.navigation)(source)
        || !(config.message_admission)(source)
    {
        return;
    }
    if let Some(receive) = &config.message {
        if let Ok(request) = http::Request::builder()
            .uri(source)
            .body(message.to_owned())
        {
            receive(request);
        }
    }
}

#[cfg(target_os = "linux")]
fn deliver_linux_message(config: &ViewConfig, current: &str, raw: String) {
    let Some((document, payload)) = raw
        .strip_prefix(&config.bridge_token)
        .and_then(|s| s.split_once('\n'))
    else {
        return;
    };
    // WebKit's current URI can already be the next provisional navigation.
    // Reject messages from a document that was never authorized, even when
    // the engine now reports a trusted URL. Same-origin history updates
    // remain legal if both URLs pass the caller's policy.
    let origin = |uri: &str| {
        let u = uri
            .split_once('#')
            .map_or(uri, |(head, _)| head)
            .parse::<http::Uri>()
            .ok()?;
        Some((
            u.scheme_str()?.to_owned(),
            u.authority()?.as_str().to_owned(),
        ))
    };
    if origin(document).is_none()
        || origin(document) != origin(current)
        || !(config.navigation)(document)
        || !(config.message_admission)(document)
    {
        return;
    }
    deliver_message(config, current, format!("{}{payload}", config.bridge_token));
}
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "linux")]
pub use linux::{DesktopWindow, WebView};
#[cfg(target_os = "macos")]
pub use macos::{DesktopWindow, WebView};
#[cfg(target_os = "windows")]
pub use windows::{DesktopWindow, WebView};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_deny_and_explicit_origin() {
        assert!(ViewConfig::new("https://example.test").check().is_err());
        let c = ViewConfig::new("https://example.test/")
            .allow_navigation(|u| u.starts_with("https://example.test/"));
        assert!(c.check().is_ok());
        assert!(!(c.navigation)("https://example.test.evil/"));
        assert!(!(c.navigation)("file:///home/user/file"));
        let broad = ViewConfig::new("https://example.test/").allow_navigation(|_| true);
        for url in [
            "file://localhost/etc/passwd",
            "ftp://example.test/",
            "javascript://example.test/",
            "unknown://example.test/",
        ] {
            assert!(!(broad.navigation)(url), "{url}");
        }
        assert!((broad.navigation)("remake-demo://app/index.html"));
        assert!(ViewConfig::new("https://example.test")
            .protocol("http", |_| denied())
            .is_err());
    }
    #[test]
    fn bridge_rejects_bad_origin_and_oversized_payload() {
        let seen = Rc::new(std::cell::Cell::new(0));
        let count = seen.clone();
        let mut c = ViewConfig::new("https://example.test/")
            .allow_navigation(|u| u == "https://example.test/")
            .on_message(
                |u| u == "https://example.test/",
                move |_| count.set(count.get() + 1),
            );
        c.prepare().unwrap();
        deliver_message(&c, "https://evil.test/", format!("{}hello", c.bridge_token));
        deliver_message(
            &c,
            "https://example.test/",
            format!(
                "{}{}",
                c.bridge_token,
                "x".repeat(8 * 1024 * 1024 + 64 * 1024 + 128 + 1)
            ),
        );
        deliver_message(&c, "https://example.test/", "untrusted frame".into());
        deliver_message(
            &c,
            "https://example.test/",
            format!("{}hello", c.bridge_token),
        );
        assert_eq!(seen.get(), 1);
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_message_cannot_be_reattributed_after_navigation() {
        let seen = Rc::new(std::cell::Cell::new(0));
        let counter = seen.clone();
        let mut c = ViewConfig::new("https://trusted.test/")
            .allow_navigation(|_| true)
            .on_message(
                |uri| uri.starts_with("https://trusted.test/"),
                move |_| counter.set(counter.get() + 1),
            );
        c.prepare().unwrap();
        let current = "https://trusted.test/";
        deliver_linux_message(
            &c,
            current,
            format!("{}https://untrusted.test/\nforged", c.bridge_token),
        );
        deliver_linux_message(
            &c,
            current,
            format!("{}https://trusted.test/\nvalid", c.bridge_token),
        );
        assert_eq!(seen.get(), 1);
    }
}
