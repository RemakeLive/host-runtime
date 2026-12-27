use super::*;
use gtk::{gio, glib, prelude::*};
use javascriptcore::ValueExt;
use webkit2gtk::PermissionRequestExt;
use webkit2gtk::{
    DownloadExt, NavigationPolicyDecisionExt, PolicyDecisionExt, SecurityManagerExt, SettingsExt,
    URIRequestExt, URISchemeRequestExt, URISchemeResponseExt, UserContentManagerExt, WebContextExt,
    WebInspectorExt, WebViewExt,
};
use webkit2gtk::{
    LoadEvent, NavigationPolicyDecision, PolicyDecisionType, UserContentInjectedFrames,
    UserScriptInjectionTime,
};

pub struct DesktopWindow {
    window: gtk::Window,
    content: gtk::Box,
}
impl DesktopWindow {
    pub fn new(title: &str, width: i32, height: i32) -> Result<Self> {
        if !gtk::is_initialized() {
            gtk::init()?;
        }
        if !gtk::is_initialized_main_thread() {
            return Err("GTK main thread required".into());
        }
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title(title);
        window.set_default_size(width.max(1), height.max(1));
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        window.add(&content);
        window.connect_delete_event(|_, _| {
            gtk::main_quit();
            glib::Propagation::Stop
        });
        Ok(Self { window, content })
    }
    pub fn content(&self) -> &gtk::Box {
        &self.content
    }
    pub fn show(&self) {
        self.window.show_all();
    }
    pub fn run(&self) {
        self.show();
        gtk::main();
    }
    pub fn close(&self) {
        self.window.close();
    }
}
pub struct WebView {
    view: webkit2gtk::WebView,
    manager: webkit2gtk::UserContentManager,
    ipc: Option<glib::SignalHandlerId>,
    _context: webkit2gtk::WebContext,
}
impl WebView {
    pub fn new(window: &DesktopWindow, config: ViewConfig) -> Result<Self> {
        Self::in_container(window.content(), config)
    }
    pub fn in_container(
        container: &impl IsA<gtk::Container>,
        mut config: ViewConfig,
    ) -> Result<Self> {
        config.prepare()?;
        let url = config.url.clone();
        let config = Rc::new(config);
        let context = if let Some(dir) = &config.data_dir {
            let dir = dir.to_str().ok_or("non-UTF8 WebView data directory")?;
            let manager = webkit2gtk::WebsiteDataManager::builder()
                .base_data_directory(dir)
                .base_cache_directory(dir)
                .build();
            webkit2gtk::WebContext::with_website_data_manager(&manager)
        } else {
            webkit2gtk::WebContext::new_ephemeral()
        };
        let manager = webkit2gtk::UserContentManager::new();
        let settings = webkit2gtk::Settings::new();
        settings.set_enable_developer_extras(config.devtools);
        settings.set_media_playback_requires_user_gesture(!config.autoplay);
        // Register app schemes in a fresh context; untrusted routes remain
        // the caller's responsibility. Preserve response headers/status.
        for (scheme, respond) in &config.protocols {
            let respond = respond.clone();
            context.register_uri_scheme(scheme, move |r| {
                let response = (|| {
                    let uri = r.uri()?;
                    let method = r.http_method()?;
                    let mut b = http::Request::builder()
                        .uri(uri.as_str())
                        .method(method.as_str());
                    if let Some(headers) = r.http_headers() {
                        headers.foreach(|name, value| {
                            if let (Ok(n), Ok(v)) = (
                                http::header::HeaderName::from_bytes(name.as_bytes()),
                                http::HeaderValue::from_str(value),
                            ) {
                                if let Some(h) = b.headers_mut() {
                                    h.append(n, v);
                                }
                            }
                        });
                    }
                    let request = b.body(Vec::new()).ok()?;
                    // Existing asset endpoints are read-only. Never silently
                    // discard a non-GET/HEAD request body.
                    Some(
                        if request.method() == http::Method::GET
                            || request.method() == http::Method::HEAD
                        {
                            respond(request)
                        } else {
                            denied()
                        },
                    )
                })()
                .unwrap_or_else(denied);
                let (parts, body) = response.into_parts();
                let bytes = glib::Bytes::from_owned(body.into_owned());
                let stream = gio::MemoryInputStream::from_bytes(&bytes);
                let native = webkit2gtk::URISchemeResponse::new(&stream, bytes.len() as i64);
                native.set_status(
                    u32::from(parts.status.as_u16()),
                    parts.status.canonical_reason(),
                );
                let headers = soup::MessageHeaders::new(soup::MessageHeadersType::Response);
                for (n, v) in &parts.headers {
                    if let Ok(v) = v.to_str() {
                        headers.append(n.as_str(), v);
                    }
                }
                if let Some(content_type) = parts
                    .headers
                    .get(http::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                {
                    native.set_content_type(content_type);
                }
                native.set_http_headers(headers);
                r.finish_with_response(&native);
            });
            if let Some(security) = context.security_manager() {
                security.register_uri_scheme_as_secure(scheme);
                security.register_uri_scheme_as_cors_enabled(scheme);
            }
        }
        let view = webkit2gtk::WebView::builder()
            .web_context(&context)
            .user_content_manager(&manager)
            .settings(&settings)
            .build();
        if config.message.is_some() {
            // Expose bridge only to the top frame. The origin and caller's
            // per-document capability still gate delivery on the Rust side.
            manager.add_script(&webkit2gtk::UserScript::new(
                &config.bridge_script("window.webkit.messageHandlers.remakeHost.postMessage.bind(window.webkit.messageHandlers.remakeHost)"),
                UserContentInjectedFrames::TopFrame, UserScriptInjectionTime::Start, &[], &[]));
        }
        for script in &config.scripts {
            manager.add_script(&webkit2gtk::UserScript::new(
                script,
                UserContentInjectedFrames::TopFrame,
                UserScriptInjectionTime::Start,
                &[],
                &[],
            ));
        }
        let callback = config.clone();
        view.connect_decide_policy(move |_, decision, kind| {
            if matches!(kind, PolicyDecisionType::NewWindowAction) {
                decision.ignore();
                return true;
            }
            if let Ok(navigation) = decision.clone().downcast::<NavigationPolicyDecision>() {
                let permitted = navigation
                    .navigation_action()
                    .and_then(|a| a.request())
                    .and_then(|r| r.uri())
                    .is_some_and(|uri| (callback.navigation)(uri.as_str()));
                if permitted {
                    decision.use_();
                } else {
                    decision.ignore();
                }
                return true;
            }
            false
        });
        // Pop-ups and downloads are denied until explicitly designed.
        view.connect_create(|_, _| None);
        view.connect_permission_request(|_, request| {
            request.deny();
            true
        });
        context.connect_download_started(|_, download| download.cancel());
        let callbacks = config.clone();
        view.connect_load_changed(move |view, event| {
            if let Some(load) = &callbacks.page_load {
                match event {
                    LoadEvent::Started => {
                        load(PageLoad::Started, view.uri().as_deref().unwrap_or(""))
                    }
                    LoadEvent::Finished => {
                        load(PageLoad::Finished, view.uri().as_deref().unwrap_or(""))
                    }
                    _ => {}
                }
            }
        });
        let ipc = if config.message.is_some() {
            let weak = view.downgrade();
            let id =
                manager.connect_script_message_received(Some("remakeHost"), move |_, message| {
                    let Some(view) = weak.upgrade() else { return };
                    let Some(source) = view.uri() else { return };
                    let Some(value) = message.js_value() else {
                        return;
                    };
                    if !value.is_string() {
                        return;
                    }
                    let message = value.to_str().to_string();
                    deliver_message(&config, source.as_str(), message);
                });
            if !manager.register_script_message_handler("remakeHost") {
                manager.disconnect(id);
                return Err("could not register IPC".into());
            }
            Some(id)
        } else {
            None
        };
        container.add(&view);
        view.set_hexpand(true);
        view.set_vexpand(true);
        view.show();
        view.load_uri(&url);
        Ok(Self {
            view,
            manager,
            ipc,
            _context: context,
        })
    }
    pub fn evaluate_script(&self, script: &str) -> Result<()> {
        if script.as_bytes().contains(&0) {
            return Err("script contains NUL".into());
        }
        self.view
            .evaluate_javascript(script, None, None, gio::Cancellable::NONE, |_| {});
        Ok(())
    }
    pub fn reload(&self) {
        self.view.reload();
    }
    pub fn focus(&self) {
        self.view.grab_focus();
    }
    pub fn open_devtools(&self) {
        if let Some(inspector) = self.view.inspector() {
            inspector.show();
        }
    }
}
impl Drop for WebView {
    fn drop(&mut self) {
        if let Some(id) = self.ipc.take() {
            self.manager.unregister_script_message_handler("remakeHost");
            self.manager.disconnect(id);
        }
        self.view.stop_loading();
        // Native GTK widgets are owned by their container. Unparent before
        // releasing the Rust handle; no self-referential signal remains.
        if let Some(parent) = self
            .view
            .parent()
            .and_then(|p| p.downcast::<gtk::Container>().ok())
        {
            parent.remove(&self.view);
        }
    }
}
