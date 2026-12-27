use super::*;
use crate::windowing::{
    dpi::PhysicalSize,
    event::{ElementState, KeyEvent, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
    window::{WindowAttributes, WindowId},
    NativeEvents,
};
use gtk::{gio, glib, prelude::*};
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn inspector_shortcut(key: gtk::gdk::keys::Key, state: gtk::gdk::ModifierType) -> bool {
    use gtk::gdk::{keys::constants, ModifierType as M};
    let modifiers = state
        & (M::CONTROL_MASK
            | M::SHIFT_MASK
            | M::MOD1_MASK
            | M::SUPER_MASK
            | M::META_MASK
            | M::HYPER_MASK);
    (key == constants::F12 && modifiers.is_empty())
        || ((key == constants::I || key == constants::i)
            && modifiers == (M::CONTROL_MASK | M::SHIFT_MASK))
}

fn inspector_enabled(view: &webkit2gtk::WebView) -> bool {
    WebViewExt::settings(view).is_some_and(|s| s.enables_developer_extras())
}

use javascriptcore::ValueExt;
use webkit2gtk::{
    DownloadExt, NavigationPolicyDecisionExt, PolicyDecisionExt, SecurityManagerExt, SettingsExt,
    URIRequestExt, URISchemeRequestExt, URISchemeResponseExt, UserContentManagerExt, WebContextExt,
    WebInspectorExt, WebViewExt,
};
use webkit2gtk::{
    LoadEvent, NavigationPolicyDecision, PolicyDecisionType, UserContentInjectedFrames,
    UserScriptInjectionTime,
};
use webkit2gtk::{PermissionRequestExt, WebsiteDataManagerExt};

pub struct DesktopWindow {
    id: WindowId,
    window: gtk::Window,
    content: gtk::Box,
    direct_loop: Option<glib::MainLoop>,
    closed: Rc<std::cell::Cell<bool>>,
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
        let direct_loop = glib::MainLoop::new(None, false);
        let closed = Rc::new(std::cell::Cell::new(false));
        let loop_ = direct_loop.clone();
        let flag = closed.clone();
        window.connect_delete_event(move |window, _| {
            flag.set(true);
            window.hide();
            loop_.quit();
            glib::Propagation::Stop
        });
        Ok(Self {
            id: WindowId::from(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            window,
            content,
            direct_loop: Some(direct_loop),
            closed,
        })
    }
    pub fn default_attributes() -> WindowAttributes {
        WindowAttributes::default()
    }
    pub(crate) fn from_attributes(attrs: WindowAttributes, events: NativeEvents) -> Result<Self> {
        if !gtk::is_initialized_main_thread() {
            return Err("GTK main thread required".into());
        }
        let this = Self {
            id: WindowId::from(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
            window: gtk::Window::new(gtk::WindowType::Toplevel),
            content: gtk::Box::new(gtk::Orientation::Vertical, 0),
            direct_loop: None,
            closed: Rc::new(std::cell::Cell::new(false)),
        };
        this.window.add(&this.content);
        this.content.show();
        this.window.set_title(&attrs.title);
        this.window
            .set_default_size(attrs.size.width as i32, attrs.size.height as i32);
        this.window.set_resizable(attrs.resizable);
        if let Some(min) = attrs.min {
            this.window
                .set_size_request(min.width as i32, min.height as i32)
        }
        if let Some(icon) = attrs.icon {
            let bytes = glib::Bytes::from_owned(icon.rgba);
            let pix = gtk::gdk_pixbuf::Pixbuf::from_bytes(
                &bytes,
                gtk::gdk_pixbuf::Colorspace::Rgb,
                true,
                8,
                icon.width as i32,
                icon.height as i32,
                icon.width as i32 * 4,
            );
            this.window.set_icon(Some(&pix));
        }
        let id = this.id;
        let q = events.clone();
        this.window.connect_delete_event(move |_, _| {
            q.borrow_mut().push_back((id, WindowEvent::CloseRequested));
            glib::Propagation::Stop
        });
        let q = events.clone();
        this.window
            .connect_destroy(move |_| q.borrow_mut().push_back((id, WindowEvent::Destroyed)));
        let q = events.clone();
        this.window.connect_size_allocate(move |_, r| {
            q.borrow_mut().push_back((
                id,
                WindowEvent::Resized(PhysicalSize::new(
                    r.width().max(1) as u32,
                    r.height().max(1) as u32,
                )),
            ))
        });
        let q = events.clone();
        this.window.connect_focus_in_event(move |_, _| {
            q.borrow_mut().push_back((id, WindowEvent::Focused(true)));
            glib::Propagation::Proceed
        });
        let q = events.clone();
        this.window.connect_focus_out_event(move |_, _| {
            q.borrow_mut().push_back((id, WindowEvent::Focused(false)));
            glib::Propagation::Proceed
        });
        this.window.connect_key_press_event(move |window, e| {
            // The focused WebView handles its native inspector shortcut below.
            // Do not enqueue a second F12 for application event handlers.
            if inspector_shortcut(e.keyval(), e.state())
                && window
                    .focused_widget()
                    .and_then(|w| w.downcast::<webkit2gtk::WebView>().ok())
                    .is_some_and(|v| inspector_enabled(&v))
            {
                return glib::Propagation::Proceed;
            }
            let key = match e.keyval() {
                gtk::gdk::keys::constants::F5 => KeyCode::F5,
                gtk::gdk::keys::constants::F12 => KeyCode::F12,
                _ => return glib::Propagation::Proceed,
            };
            events.borrow_mut().push_back((
                id,
                WindowEvent::KeyboardInput {
                    event: KeyEvent {
                        state: ElementState::Pressed,
                        repeat: false,
                        physical_key: PhysicalKey::Code(key),
                    },
                },
            ));
            glib::Propagation::Proceed
        });
        this.set_visible(attrs.visible);
        Ok(this)
    }
    pub fn id(&self) -> WindowId {
        self.id
    }
    pub fn inner_size(&self) -> PhysicalSize<u32> {
        let (w, h) = self.window.size();
        PhysicalSize::new(w.max(1) as u32, h.max(1) as u32)
    }
    pub fn set_visible(&self, value: bool) {
        self.window.set_visible(value)
    }
    pub fn set_minimized(&self, value: bool) {
        if value {
            self.window.iconify()
        } else {
            self.window.deiconify()
        }
    }
    pub fn focus_window(&self) {
        self.window.present()
    }
    pub fn content(&self) -> &gtk::Box {
        &self.content
    }
    pub fn show(&self) {
        self.window.show_all();
    }
    pub fn run(&self) {
        if self.closed.get() {
            return;
        }
        self.show();
        if let Some(loop_) = &self.direct_loop {
            loop_.run();
        }
    }
    pub fn close(&self) {
        if let Some(loop_) = &self.direct_loop {
            self.closed.set(true);
            self.window.hide();
            loop_.quit();
        } else {
            self.window.close();
        }
    }
}
#[allow(unsafe_code)]
impl Drop for DesktopWindow {
    fn drop(&mut self) {
        // GTK owns the native surface until destroy, independently of the
        // GObject reference count. Close it explicitly on the owning thread.
        // SAFETY: this window is owned by this handle and all calls are on GTK's UI thread.
        unsafe {
            self.window.destroy();
        }
    }
}
pub struct WebView {
    view: webkit2gtk::WebView,
    manager: webkit2gtk::UserContentManager,
    ipc: std::cell::RefCell<Option<glib::SignalHandlerId>>,
    _context: webkit2gtk::WebContext,
}
impl WebView {
    pub fn new(window: &DesktopWindow, config: ViewConfig) -> Result<Self> {
        // Native child windows track the parent content allocation automatically.
        let mut config = config;
        config.bounds = None;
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
            if let Some(cookies) = manager.cookie_manager() {
                use webkit2gtk::CookieManagerExt;
                cookies.set_persistent_storage(
                    &std::path::Path::new(dir).join("cookies").to_string_lossy(),
                    webkit2gtk::CookiePersistentStorage::Text,
                );
            }
            webkit2gtk::WebContext::with_website_data_manager(&manager)
        } else {
            // Match the prior non-incognito WebKit default and preserve its
            // existing cookies, localStorage and IndexedDB directories.
            webkit2gtk::WebContext::builder().build()
        };
        let manager = webkit2gtk::UserContentManager::new();
        let settings = webkit2gtk::Settings::new();
        settings.set_enable_developer_extras(config.devtools);
        settings.set_javascript_can_access_clipboard(true);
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
        // GTK dispatches the focused widget's key event before WebKit's default
        // handler. Register on the view itself, including standalone windows
        // that do not use the application's event loop.
        if config.devtools {
            view.connect_key_press_event(|view, event| {
                if inspector_shortcut(event.keyval(), event.state()) && inspector_enabled(view) {
                    if let Some(inspector) = view.inspector() {
                        inspector.show();
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            });
        }
        if config.message.is_some() {
            // Expose bridge only to the top frame. The origin and caller's
            // per-view capability plus captured document URL still gate delivery on the Rust side.
            manager.add_script(&webkit2gtk::UserScript::new(
                &config.linux_bridge_script(),
                UserContentInjectedFrames::TopFrame,
                UserScriptInjectionTime::Start,
                &[],
                &[],
            ));
        }
        for (script, owner_only) in &config.scripts {
            manager.add_script(&webkit2gtk::UserScript::new(
                script,
                if *owner_only {
                    UserContentInjectedFrames::TopFrame
                } else {
                    UserContentInjectedFrames::AllFrames
                },
                UserScriptInjectionTime::Start,
                &[],
                &[],
            ));
        }
        let callback = config.clone();
        view.connect_decide_policy(move |_, decision, kind| {
            if matches!(kind, PolicyDecisionType::NewWindowAction) {
                if let Some(callback) = &callback.popup {
                    if let Some(url) = decision
                        .clone()
                        .downcast::<NavigationPolicyDecision>()
                        .ok()
                        .and_then(|n| n.navigation_action())
                        .and_then(|a| a.request())
                        .and_then(|r| r.uri())
                    {
                        callback(url.to_string());
                    }
                }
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
        let download_handler = config.download.clone();
        context.connect_download_started(move |_, download| {
            let Some(handler) = download_handler.clone() else {
                download.cancel();
                return;
            };
            download.connect_decide_destination(move |download, suggested| {
                let url = download
                    .request()
                    .and_then(|r| r.uri())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let base = glib::user_special_dir(glib::UserDirectory::Downloads)
                    .unwrap_or_else(glib::home_dir);
                let filename = std::path::Path::new(suggested)
                    .file_name()
                    .unwrap_or_else(|| std::ffi::OsStr::new("download"));
                let mut destination = base.join(filename);
                if !handler(url, &mut destination) {
                    download.cancel();
                    return true;
                }
                if let Some(parent) = destination.parent() {
                    if std::fs::create_dir_all(parent).is_err() {
                        download.cancel();
                        return true;
                    }
                }
                // Let WebKit reject existing files rather than overwriting them.
                download.set_allow_overwrite(false);
                match glib::filename_to_uri(&destination, None) {
                    Ok(uri) => download.set_destination(&uri),
                    Err(_) => download.cancel(),
                }
                true
            });
        });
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
        let config_bounds = config.bounds;
        let focused = config.focused;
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
                    deliver_linux_message(&config, source.as_str(), message);
                });
            if !manager.register_script_message_handler("remakeHost") {
                manager.disconnect(id);
                return Err("could not register IPC".into());
            }
            Some(id)
        } else {
            None
        };
        if let Some(bounds) = config_bounds {
            let fixed = container
                .clone()
                .upcast::<gtk::Container>()
                .downcast::<gtk::Fixed>()
                .map_err(|_| "explicit bounds require a GtkFixed container")?;
            fixed.put(&view, bounds.position.x, bounds.position.y);
            view.set_size_request(
                bounds.size.width.min(i32::MAX as u32) as i32,
                bounds.size.height.min(i32::MAX as u32) as i32,
            );
        } else {
            container.add(&view);
            view.set_hexpand(true);
            view.set_vexpand(true);
        }
        view.show();
        if focused {
            view.grab_focus();
        }
        view.load_uri(&url);
        Ok(Self {
            view,
            manager,
            ipc: std::cell::RefCell::new(ipc),
            _context: context,
        })
    }
    /// Idempotent bridge retirement before native window destruction.
    pub fn disconnect_ipc(&self) -> u64 {
        if let Some(id) = self.ipc.borrow_mut().take() {
            self.manager.unregister_script_message_handler("remakeHost");
            self.manager.disconnect(id);
            1
        } else {
            0
        }
    }
    pub fn evaluate_script(&self, script: &str) -> Result<()> {
        if script.as_bytes().contains(&0) {
            return Err("script contains NUL".into());
        }
        self.view
            .evaluate_javascript(script, None, None, gio::Cancellable::NONE, |_| {});
        Ok(())
    }
    pub fn reload(&self) -> Result<()> {
        self.view.reload();
        Ok(())
    }
    pub fn focus(&self) -> Result<()> {
        self.view.grab_focus();
        Ok(())
    }
    pub fn url(&self) -> Result<String> {
        self.view
            .uri()
            .map(|x| x.to_string())
            .ok_or_else(|| "no current URI".into())
    }
    pub fn set_visible(&self, value: bool) -> Result<()> {
        self.view.set_visible(value);
        Ok(())
    }
    pub fn set_bounds(&self, bounds: crate::Rect) -> Result<()> {
        if let Some(fixed) = self
            .view
            .parent()
            .and_then(|p| p.downcast::<gtk::Fixed>().ok())
        {
            fixed.move_(&self.view, bounds.position.x, bounds.position.y);
            self.view.set_size_request(
                bounds.size.width.min(i32::MAX as u32) as i32,
                bounds.size.height.min(i32::MAX as u32) as i32,
            );
            Ok(())
        } else {
            Err("explicit bounds require a GtkFixed container; GtkBox uses layout".into())
        }
    }
    pub fn webview(&self) -> webkit2gtk::WebView {
        self.view.clone()
    }
    pub fn open_devtools(&self) {
        if inspector_enabled(&self.view) {
            if let Some(inspector) = self.view.inspector() {
                inspector.show();
            }
        }
    }
}
impl Drop for WebView {
    fn drop(&mut self) {
        self.disconnect_ipc();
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

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    use gtk::gdk::{keys::constants as K, ModifierType as M};
    #[test]
    fn only_inspector_shortcuts_match() {
        assert!(inspector_shortcut(K::F12, M::empty()));
        assert!(inspector_shortcut(K::F12, M::LOCK_MASK));
        assert!(inspector_shortcut(K::I, M::CONTROL_MASK | M::SHIFT_MASK));
        assert!(inspector_shortcut(K::i, M::CONTROL_MASK | M::SHIFT_MASK));
        assert!(!inspector_shortcut(K::i, M::CONTROL_MASK));
        assert!(!inspector_shortcut(K::F12, M::MOD1_MASK));
        assert!(!inspector_shortcut(
            K::I,
            M::CONTROL_MASK | M::SHIFT_MASK | M::SUPER_MASK
        ));
        assert!(!inspector_shortcut(K::F5, M::empty()));
    }
}
