//! Native AppKit / WKWebView foundation. Only the main thread may own these handles.
#![allow(unsafe_code, non_snake_case)]
use super::*;
use crate::windowing::{
    dpi::PhysicalSize,
    event::WindowEvent,
    window::{WindowAttributes, WindowId},
    NativeEvents,
};
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{NSObjectProtocol, ProtocolObject},
    AllocAnyThread, DeclaredClass, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_web_kit::*;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
struct WindowDelegateState {
    id: WindowId,
    events: Option<NativeEvents>,
}
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind=MainThreadOnly]
    #[ivars=WindowDelegateState]
    struct WindowDelegate;
    unsafe impl NSObjectProtocol for WindowDelegate {}
    unsafe impl NSWindowDelegate for WindowDelegate {
        #[unsafe(method(windowShouldClose:))]
        fn windowShouldClose(&self, _: &NSWindow) -> bool {
            let s = self.ivars();
            if let Some(events) = &s.events {
                events
                    .borrow_mut()
                    .push_back((s.id, WindowEvent::CloseRequested));
                false
            } else {
                true
            }
        }
        #[unsafe(method(windowDidBecomeKey:))]
        fn windowDidBecomeKey(&self, _: &NSNotification) {
            let s = self.ivars();
            if let Some(events) = &s.events {
                events
                    .borrow_mut()
                    .push_back((s.id, WindowEvent::Focused(true)));
            }
        }
        #[unsafe(method(windowDidResignKey:))]
        fn windowDidResignKey(&self, _: &NSNotification) {
            let s = self.ivars();
            if let Some(events) = &s.events {
                events
                    .borrow_mut()
                    .push_back((s.id, WindowEvent::Focused(false)));
            }
        }
        #[unsafe(method(windowWillClose:))]
        fn windowWillClose(&self, _: &NSNotification) {
            let s = self.ivars();
            if let Some(events) = &s.events {
                events
                    .borrow_mut()
                    .push_back((s.id, WindowEvent::Destroyed));
            } else {
                let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
                if app.isRunning() {
                    app.stop(None);
                    if let Some(event) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                        NSEventType::ApplicationDefined, NSPoint::new(0.,0.), NSEventModifierFlags::empty(), 0., 0, None, 0, 0, 0
                    ) { app.postEvent_atStart(&event,false); }
                }
            }
        }
    }
);
pub struct DesktopWindow {
    id: WindowId,
    window: Retained<NSWindow>,
    content: Retained<NSView>,
    _delegate: Retained<WindowDelegate>,
}
impl DesktopWindow {
    pub fn default_attributes() -> WindowAttributes {
        WindowAttributes::default()
    }
    pub fn new(title: &str, width: i32, height: i32) -> Result<Self> {
        Self::create(
            WindowAttributes::default()
                .with_title(title)
                .with_inner_size(PhysicalSize::new(width.max(1) as u32, height.max(1) as u32))
                .with_visible(false),
            None,
        )
    }
    pub(crate) fn from_attributes(attrs: WindowAttributes, events: NativeEvents) -> Result<Self> {
        Self::create(attrs, Some(events))
    }
    fn create(attrs: WindowAttributes, events: Option<NativeEvents>) -> Result<Self> {
        let mtm = MainThreadMarker::new().ok_or("AppKit main thread required")?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let mut style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable;
        if attrs.resizable {
            style |= NSWindowStyleMask::Resizable
        }
        let id = WindowId::from(NEXT_ID.fetch_add(1, Ordering::Relaxed));
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(
                    NSPoint::new(0., 0.),
                    NSSize::new(attrs.size.width as f64, attrs.size.height as f64),
                ),
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) }
        window.setTitle(&NSString::from_str(&attrs.title));
        window.center();
        if let Some(min) = attrs.min {
            window.setContentMinSize(NSSize::new(min.width as f64, min.height as f64))
        }
        if let Some(icon) = attrs.icon {
            // Apply RGBA icon to the application dock, since AppKit has no per-window icon.
            let bitmap = unsafe {
                NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(NSBitmapImageRep::alloc(),std::ptr::null_mut(),icon.width as isize,icon.height as isize,8,4,true,false,NSDeviceRGBColorSpace,NSBitmapFormat::AlphaNonpremultiplied,(icon.width*4) as isize,32)
            };
            if let Some(bitmap) = bitmap.filter(|b| !b.bitmapData().is_null()) {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        icon.rgba.as_ptr(),
                        bitmap.bitmapData(),
                        icon.rgba.len(),
                    );
                }
                let image = NSImage::initWithSize(
                    NSImage::alloc(),
                    NSSize::new(icon.width as f64, icon.height as f64),
                );
                image.addRepresentation(&bitmap);
                unsafe {
                    app.setApplicationIconImage(Some(&image));
                }
            }
        }
        let d = mtm.alloc().set_ivars(WindowDelegateState { id, events });
        let delegate: Retained<WindowDelegate> = unsafe { msg_send![super(d), init] };
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let content = window.contentView().ok_or("window content unavailable")?;
        let this = Self {
            id,
            window,
            content,
            _delegate: delegate,
        };
        this.set_visible(attrs.visible);
        Ok(this)
    }
    pub fn id(&self) -> WindowId {
        self.id
    }
    pub fn inner_size(&self) -> PhysicalSize<u32> {
        let r = self.window.contentRectForFrameRect(self.window.frame());
        PhysicalSize::new(r.size.width.max(1.) as u32, r.size.height.max(1.) as u32)
    }
    pub fn set_visible(&self, value: bool) {
        if value {
            self.window.makeKeyAndOrderFront(None)
        } else {
            self.window.orderOut(None)
        }
    }
    pub fn set_minimized(&self, value: bool) {
        if value {
            self.window.miniaturize(None)
        } else {
            self.window.deminiaturize(None)
        }
    }
    pub fn focus_window(&self) {
        self.window.makeKeyAndOrderFront(None)
    }
    pub fn show(&self) {
        self.set_visible(true)
    }
    pub fn close(&self) {
        self.window.performClose(None);
    }
    pub fn run(&self) {
        self.show();
        NSApplication::sharedApplication(MainThreadMarker::new().unwrap()).run()
    }
}
impl Drop for DesktopWindow {
    fn drop(&mut self) {
        // The delegate is retained by self; windowWillClose delivers Destroyed.
        self.window.close();
        self.window.setDelegate(None);
    }
}
impl raw_window_handle::HasWindowHandle for DesktopWindow {
    fn window_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError>
    {
        let ptr = std::ptr::NonNull::new(Retained::as_ptr(&self.content) as *mut std::ffi::c_void)
            .ok_or(raw_window_handle::HandleError::Unavailable)?;
        Ok(unsafe {
            raw_window_handle::WindowHandle::borrow_raw(raw_window_handle::RawWindowHandle::AppKit(
                raw_window_handle::AppKitWindowHandle::new(ptr),
            ))
        })
    }
}
impl raw_window_handle::HasDisplayHandle for DesktopWindow {
    fn display_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError>
    {
        Ok(raw_window_handle::DisplayHandle::appkit())
    }
}

struct DelegateState {
    config: Rc<ViewConfig>,
}
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind=MainThreadOnly]
    #[ivars=DelegateState]
    struct ViewDelegate;
    unsafe impl NSObjectProtocol for ViewDelegate {}
    unsafe impl WKUIDelegate for ViewDelegate {
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        unsafe fn webView_requestMediaCapturePermissionForOrigin_initiatedByFrame_type_decisionHandler(
            &self,
            _: &WKWebView,
            _: &WKSecurityOrigin,
            _: &WKFrameInfo,
            _: WKMediaCaptureType,
            handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            handler.call((WKPermissionDecision::Deny,));
        }
    }
    unsafe impl WKNavigationDelegate for ViewDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        unsafe fn webView_decidePolicyForNavigationAction_decisionHandler(
            &self,
            _: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            let url = action
                .request()
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|u| u.to_string());
            if action.targetFrame().is_none() {
                if let (Some(callback), Some(url)) = (&self.ivars().config.popup, url.as_ref()) {
                    callback(url.clone());
                }
                decision.call((WKNavigationActionPolicy::Cancel,));
                return;
            }
            let allowed = url.is_some_and(|u| (self.ivars().config.navigation)(&u));
            decision.call((if allowed {
                WKNavigationActionPolicy::Allow
            } else {
                WKNavigationActionPolicy::Cancel
            },));
        }
        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        unsafe fn webView_didStartProvisionalNavigation(
            &self,
            view: &WKWebView,
            _: Option<&WKNavigation>,
        ) {
            self.load(view, PageLoad::Started)
        }
        #[unsafe(method(webView:didFinishNavigation:))]
        unsafe fn webView_didFinishNavigation(&self, view: &WKWebView, _: Option<&WKNavigation>) {
            self.load(view, PageLoad::Finished)
        }
    }
    unsafe impl WKScriptMessageHandler for ViewDelegate {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        unsafe fn userContentController_didReceiveScriptMessage(
            &self,
            _: &WKUserContentController,
            message: &WKScriptMessage,
        ) {
            let frame = message.frameInfo();
            if !frame.isMainFrame() {
                return;
            }
            let Some(url) = frame.request().URL().and_then(|u| u.absoluteString()) else {
                return;
            };
            if let Ok(body) = message.body().downcast::<NSString>() {
                deliver_message(&self.ivars().config, &url.to_string(), body.to_string());
            }
        }
    }
    unsafe impl WKURLSchemeHandler for ViewDelegate {
        #[unsafe(method(webView:startURLSchemeTask:))]
        unsafe fn webView_startURLSchemeTask(
            &self,
            _: &WKWebView,
            task: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
            let request = task.request();
            let Some(url) = request.URL() else {
                let error = NSError::errorWithDomain_code_userInfo(
                    &NSString::from_str("RemakeNative"),
                    1,
                    None,
                );
                task.didFailWithError(&error);
                return;
            };
            let source = url
                .absoluteString()
                .map(|u| u.to_string())
                .unwrap_or_default();
            let method = request
                .HTTPMethod()
                .map(|u| u.to_string())
                .unwrap_or_default();
            let mut b = http::Request::builder().uri(source).method(method.as_str());
            if let Some(headers) = request.allHTTPHeaderFields() {
                for name in headers.keys() {
                    if let Some(value) = headers.objectForKey(&name) {
                        if let Some(h) = b.headers_mut() {
                            if let (Ok(n), Ok(v)) = (
                                http::header::HeaderName::from_bytes(name.to_string().as_bytes()),
                                http::HeaderValue::from_str(&value.to_string()),
                            ) {
                                h.append(n, v);
                            }
                        }
                    }
                }
            }
            let response = b
                .body(Vec::new())
                .ok()
                .and_then(|r| {
                    if matches!(*r.method(), http::Method::GET | http::Method::HEAD) {
                        self.ivars()
                            .config
                            .protocols
                            .get(r.uri().scheme_str()?)
                            .map(|respond| respond(r))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(denied);
            let (parts, body) = response.into_parts();
            let headers = NSMutableDictionary::<NSString, NSString>::new();
            for (name, value) in &parts.headers {
                if let Ok(value) = value.to_str() {
                    headers.setObject_forKey(
                        &NSString::from_str(value),
                        ProtocolObject::from_ref(&*NSString::from_str(name.as_str())),
                    );
                }
            }
            if let Some(response) =
                NSHTTPURLResponse::initWithURL_statusCode_HTTPVersion_headerFields(
                    NSHTTPURLResponse::alloc(),
                    &url,
                    parts.status.as_u16() as isize,
                    Some(&NSString::from_str("HTTP/1.1")),
                    Some(&headers),
                )
            {
                task.didReceiveResponse(&response);
                task.didReceiveData(&NSData::with_bytes(&body));
                task.didFinish();
            } else {
                let error = NSError::errorWithDomain_code_userInfo(
                    &NSString::from_str("RemakeNative"),
                    1,
                    None,
                );
                task.didFailWithError(&error);
            }
        }
        #[unsafe(method(webView:stopURLSchemeTask:))]
        unsafe fn webView_stopURLSchemeTask(
            &self,
            _: &WKWebView,
            _: &ProtocolObject<dyn WKURLSchemeTask>,
        ) {
        }
    }
);
impl ViewDelegate {
    unsafe fn load(&self, view: &WKWebView, event: PageLoad) {
        if let Some(load) = &self.ivars().config.page_load {
            if let Some(url) = view.URL().and_then(|u| u.absoluteString()) {
                load(event, &url.to_string())
            }
        }
    }
}
pub struct WebView {
    view: Retained<WKWebView>,
    parent: Retained<NSView>,
    manager: Retained<WKUserContentController>,
    _delegate: Retained<ViewDelegate>,
}
impl WebView {
    pub fn new(window: &DesktopWindow, mut config: ViewConfig) -> Result<Self> {
        let mtm = MainThreadMarker::new().ok_or("WKWebView main thread required")?;
        config.prepare()?;
        if config.download.is_some() {
            return Err("custom download handler is not supported on macOS yet".into());
        }
        let config = Rc::new(config);
        let delegate = mtm.alloc().set_ivars(DelegateState {
            config: config.clone(),
        });
        let delegate: Retained<ViewDelegate> = unsafe { msg_send![super(delegate), init] };
        unsafe {
            let native = WKWebViewConfiguration::new(mtm);
            let manager = native.userContentController();
            if config.autoplay {
                native.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None)
            }
            // Default AppKit website data store; isolated explicit benchmark paths use a nonpersistent store.
            if config.data_dir.is_some() {
                native.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm))
            }
            for scheme in config.protocols.keys() {
                native.setURLSchemeHandler_forURLScheme(
                    Some(ProtocolObject::from_ref(&*delegate)),
                    &NSString::from_str(scheme),
                );
            }
            if config.message.is_some() {
                manager.addScriptMessageHandler_name(
                    ProtocolObject::from_ref(&*delegate),
                    &NSString::from_str("remakeHost"),
                );
                let script=config.bridge_script("window.webkit.messageHandlers.remakeHost.postMessage.bind(window.webkit.messageHandlers.remakeHost)");
                manager.addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(&script),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        true,
                    ),
                );
            }
            for (script, owner_only) in &config.scripts {
                manager.addUserScript(
                    &WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
                        WKUserScript::alloc(mtm),
                        &NSString::from_str(script),
                        WKUserScriptInjectionTime::AtDocumentStart,
                        *owner_only,
                    ),
                );
            }
            let bounds = window.content.bounds();
            let view =
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), bounds, &native);
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            view.setInspectable(config.devtools);
            view.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            window.content.addSubview(&view);
            if let Some(bounds) = config.bounds {
                apply_bounds(&view, &window.content, bounds);
            }
            if config.focused {
                window.window.makeFirstResponder(Some(&view));
            }
            let url =
                NSURL::URLWithString(&NSString::from_str(&config.url)).ok_or("invalid URL")?;
            view.loadRequest(&NSURLRequest::requestWithURL(&url));
            Ok(Self {
                view,
                parent: window.content.clone(),
                manager,
                _delegate: delegate,
            })
        }
    }
    pub fn evaluate_script(&self, script: &str) -> Result<()> {
        unsafe {
            self.view
                .evaluateJavaScript_completionHandler(&NSString::from_str(script), None)
        }
        Ok(())
    }
    pub fn reload(&self) -> Result<()> {
        unsafe {
            self.view.reload();
        }
        Ok(())
    }
    pub fn focus(&self) -> Result<()> {
        if let Some(window) = self.view.window() {
            window.makeFirstResponder(Some(&self.view));
        }
        Ok(())
    }
    pub fn url(&self) -> Result<String> {
        unsafe {
            self.view
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|u| u.to_string())
                .ok_or_else(|| "no current URL".into())
        }
    }
    pub fn set_visible(&self, value: bool) -> Result<()> {
        self.view.setHidden(!value);
        Ok(())
    }
    pub fn set_bounds(&self, bounds: crate::Rect) -> Result<()> {
        if self.view.window().is_none() {
            return Err("webview detached".into());
        }
        apply_bounds(&self.view, &self.parent, bounds);
        Ok(())
    }
    pub fn open_devtools(&self) {
        // WKWebView exposes inspectability, but no public API to open Web
        // Inspector. Never override a disabled configuration here.
    }
}
fn apply_bounds(view: &WKWebView, parent: &NSView, bounds: crate::Rect) {
    let area = parent.bounds();
    let width = f64::from(bounds.size.width);
    let height = f64::from(bounds.size.height);
    let x = area.origin.x + f64::from(bounds.position.x);
    let y = if parent.isFlipped() {
        area.origin.y + f64::from(bounds.position.y)
    } else {
        area.origin.y + area.size.height - f64::from(bounds.position.y) - height
    };
    view.setAutoresizingMask(if parent.isFlipped() {
        NSAutoresizingMaskOptions::ViewMaxYMargin
    } else {
        NSAutoresizingMaskOptions::ViewMinYMargin
    });
    view.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(width, height)));
}
impl Drop for WebView {
    fn drop(&mut self) {
        unsafe {
            self.manager
                .removeScriptMessageHandlerForName(&NSString::from_str("remakeHost"));
            self.view.setNavigationDelegate(None);
            self.view.setUIDelegate(None);
            self.view.stopLoading();
            self.view.removeFromSuperview();
        }
    }
}
