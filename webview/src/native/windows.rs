//! Direct Win32 and WebView2 host, all COM and HWND operations on the UI STA.
#![allow(unsafe_code)]
use super::*;
use crate::windowing::{
    dpi::PhysicalSize,
    event::{ElementState, KeyEvent, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
    window::{WindowAttributes, WindowId},
    NativeEvents,
};
use ::windows::{
    core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::{
            Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{Shell::SHCreateMemStream, WindowsAndMessaging::*},
    },
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{cell::RefCell, marker::PhantomData, sync::mpsc};
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CoTaskMemPWSTR, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    ExecuteScriptCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
};

struct Apartment;
impl Apartment {
    fn new() -> Result<Self> {
        // SAFETY: initialize the caller's STA, balance every successful call.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
struct WindowState {
    id: WindowId,
    events: Option<NativeEvents>,
    minimum: Option<PhysicalSize<u32>>,
    destroyed: std::cell::Cell<bool>,
    explicit_bounds: std::cell::Cell<bool>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
}
pub struct DesktopWindow {
    hwnd: HWND,
    class: HSTRING,
    instance: HINSTANCE,
    state: Rc<WindowState>,
    apartment: Rc<Apartment>,
    _thread: PhantomData<Rc<()>>,
    icon: Option<HICON>,
}
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);
impl DesktopWindow {
    pub fn new(title: &str, width: i32, height: i32) -> Result<Self> {
        Self::create(
            WindowAttributes::default()
                .with_title(title)
                .with_inner_size(PhysicalSize::new(width.max(1) as u32, height.max(1) as u32))
                .with_visible(false),
            None,
        )
    }
    pub fn default_attributes() -> WindowAttributes {
        WindowAttributes::default()
    }
    pub(crate) fn from_attributes(attrs: WindowAttributes, events: NativeEvents) -> Result<Self> {
        Self::create(attrs, Some(events))
    }
    fn create(attrs: WindowAttributes, events: Option<NativeEvents>) -> Result<Self> {
        let apartment = Rc::new(Apartment::new()?);
        let id = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
        let class = HSTRING::from(format!("RemakeNativeWindow-{}-{}", std::process::id(), id));
        let title = HSTRING::from(attrs.title);
        let state = Rc::new(WindowState {
            id: WindowId::from(id),
            events,
            minimum: attrs.min,
            destroyed: std::cell::Cell::new(false),
            explicit_bounds: std::cell::Cell::new(false),
            controller: RefCell::new(None),
        });
        // SAFETY: class and title are owned NUL-terminated UTF16; state is
        // installed after creation and retained until DestroyWindow returns.
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: PCWSTR(class.as_ptr()),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(::windows::core::Error::from_thread().into());
            }
            let style = if attrs.resizable {
                WS_OVERLAPPEDWINDOW
            } else {
                WS_OVERLAPPEDWINDOW & !WS_THICKFRAME & !WS_MAXIMIZEBOX
            };
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: attrs.size.width.min(i32::MAX as u32) as i32,
                bottom: attrs.size.height.min(i32::MAX as u32) as i32,
            };
            if let Err(error) =
                AdjustWindowRectEx(&mut rect, style, false, WINDOW_EX_STYLE::default())
            {
                let _ = UnregisterClassW(&class, Some(instance));
                return Err(error.into());
            }
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                &class,
                &title,
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                rect.right.saturating_sub(rect.left),
                rect.bottom.saturating_sub(rect.top),
                None,
                None,
                Some(instance),
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(e) => {
                    let _ = UnregisterClassW(&class, Some(instance));
                    return Err(e.into());
                }
            };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
            let icon = attrs.icon.and_then(|icon| {
                let mut bgra = icon.rgba;
                for pixel in bgra.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2)
                }
                let mask = vec![0u8; (icon.width as usize).div_ceil(16) * 2 * icon.height as usize];
                CreateIcon(
                    Some(instance),
                    icon.width as i32,
                    icon.height as i32,
                    1,
                    32,
                    mask.as_ptr(),
                    bgra.as_ptr(),
                )
                .ok()
            });
            if let Some(icon) = icon {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_BIG as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_SMALL as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
            }
            let result = Self {
                hwnd,
                class,
                instance,
                state,
                apartment,
                _thread: PhantomData,
                icon,
            };
            result.set_visible(attrs.visible);
            Ok(result)
        }
    }
    pub fn id(&self) -> WindowId {
        self.state.id
    }
    pub fn hwnd(&self) -> isize {
        if self.state.destroyed.get() {
            0
        } else {
            self.hwnd.0 as isize
        }
    }
    pub fn inner_size(&self) -> PhysicalSize<u32> {
        if self.state.destroyed.get() {
            return PhysicalSize::new(0, 0);
        }
        unsafe {
            let mut r = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut r);
            PhysicalSize::new(r.right.max(1) as u32, r.bottom.max(1) as u32)
        }
    }
    pub fn set_visible(&self, value: bool) {
        if self.state.destroyed.get() {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, if value { SW_SHOW } else { SW_HIDE });
        }
    }
    pub fn set_minimized(&self, value: bool) {
        if self.state.destroyed.get() {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, if value { SW_MINIMIZE } else { SW_RESTORE });
        }
    }
    pub fn focus_window(&self) {
        if self.state.destroyed.get() {
            return;
        }
        unsafe {
            let _ = SetForegroundWindow(self.hwnd);
        }
    }
    pub fn show(&self) {
        if self.state.destroyed.get() {
            return;
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
        }
    }
    pub fn close(&self) {
        if self.state.destroyed.get() {
            return;
        }
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    pub fn run(&self) {
        if self.state.destroyed.get() {
            return;
        }
        self.show();
        unsafe {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
impl Drop for DesktopWindow {
    fn drop(&mut self) {
        unsafe {
            if let Some(c) = self.state.controller.borrow_mut().take() {
                let _ = c.Close();
            }
            if !self.state.destroyed.get() {
                // Keep the state installed through WM_NCDESTROY. It clears
                // userdata and emits Destroyed before this owner releases it.
                let _ = DestroyWindow(self.hwnd);
            }
            if let Some(icon) = self.icon.take() {
                let _ = DestroyIcon(icon);
            }
            let _ = UnregisterClassW(&self.class, Some(self.instance));
        }
    }
}
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowState;
        if !p.is_null() {
            Rc::increment_strong_count(p);
            let state = Rc::from_raw(p);
            match msg {
                WM_CLOSE => {
                    if let Some(events) = &state.events {
                        events
                            .borrow_mut()
                            .push_back((state.id, WindowEvent::CloseRequested));
                    } else {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        PostQuitMessage(0);
                    }
                    return LRESULT(0);
                }
                WM_NCDESTROY => {
                    state.destroyed.set(true);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    if let Some(events) = &state.events {
                        events
                            .borrow_mut()
                            .push_back((state.id, WindowEvent::Destroyed));
                    }
                }
                WM_ACTIVATE => {
                    if let Some(events) = &state.events {
                        events.borrow_mut().push_back((
                            state.id,
                            WindowEvent::Focused((wp.0 & 0xffff) != WA_INACTIVE as usize),
                        ));
                    }
                }
                WM_GETMINMAXINFO => {
                    if let Some(min) = state.minimum {
                        let p = lp.0 as *mut MINMAXINFO;
                        if !p.is_null() {
                            let mut rect = RECT {
                                left: 0,
                                top: 0,
                                right: min.width.min(i32::MAX as u32) as i32,
                                bottom: min.height.min(i32::MAX as u32) as i32,
                            };
                            let style = WINDOW_STYLE(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32);
                            let exstyle =
                                WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
                            if AdjustWindowRectEx(&mut rect, style, false, exstyle).is_ok() {
                                (*p).ptMinTrackSize.x = rect.right.saturating_sub(rect.left);
                                (*p).ptMinTrackSize.y = rect.bottom.saturating_sub(rect.top);
                            }
                        }
                    }
                }
                WM_KEYDOWN | WM_KEYUP => {
                    let key = match wp.0 {
                        0x74 => KeyCode::F5,
                        0x7b => KeyCode::F12,
                        _ => KeyCode::Other,
                    };
                    if let Some(events) = &state.events {
                        events.borrow_mut().push_back((
                            state.id,
                            WindowEvent::KeyboardInput {
                                event: KeyEvent {
                                    state: if msg == WM_KEYDOWN {
                                        ElementState::Pressed
                                    } else {
                                        ElementState::Released
                                    },
                                    repeat: lp.0 & (1 << 30) != 0,
                                    physical_key: PhysicalKey::Code(key),
                                },
                            },
                        ));
                    }
                }
                WM_MOVE | WM_MOVING => {
                    let controller = state.controller.try_borrow().ok().and_then(|c| c.clone());
                    if let Some(c) = controller {
                        let _ = c.NotifyParentWindowPositionChanged();
                    }
                }
                WM_SIZE => {
                    if let Some(events) = &state.events {
                        let mut r = RECT::default();
                        if GetClientRect(hwnd, &mut r).is_ok() {
                            events.borrow_mut().push_back((
                                state.id,
                                WindowEvent::Resized(PhysicalSize::new(
                                    r.right.max(1) as u32,
                                    r.bottom.max(1) as u32,
                                )),
                            ))
                        }
                    }

                    if !state.explicit_bounds.get() {
                        let controller = state.controller.try_borrow().ok().and_then(|c| c.clone());
                        if let Some(c) = controller {
                            let mut rect = RECT::default();
                            if GetClientRect(hwnd, &mut rect).is_ok() {
                                let _ = c.SetBounds(rect);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}
fn read_string(
    read: impl FnOnce(*mut PWSTR) -> ::windows::core::Result<()>,
) -> ::windows::core::Result<String> {
    let mut ptr = PWSTR::null();
    read(&mut ptr)?;
    Ok(CoTaskMemPWSTR::from(ptr).to_string())
}

// Close on every unsuccessful constructor path; remove each handler before close.
pub struct WebView {
    controller: ICoreWebView2Controller,
    view: ICoreWebView2,
    window: std::rc::Weak<WindowState>,
    tokens: Vec<(u8, i64)>,
    devtools: bool,
    _apartment: Rc<Apartment>,
}
impl WebView {
    pub fn new(window: &DesktopWindow, mut config: ViewConfig) -> Result<Self> {
        if window.state.destroyed.get() {
            return Err("window already destroyed".into());
        }
        // Windows uses reserved .app HTTP origins, matching the application's
        // packaged URL translation. Never intercept arbitrary web origins.
        for scheme in config.protocols.keys() {
            let prefix = format!("{scheme}://");
            if let Some(rest) = config.url.strip_prefix(&prefix) {
                let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
                if authority != "app" {
                    return Err("application scheme authority must be app".into());
                }
                config.url = format!("http://{scheme}.app/{path}");
                break;
            }
        }
        config.prepare()?;
        if window.state.controller.borrow().is_some() {
            return Err("window already contains a view".into());
        }
        // Empty UDF deliberately preserves the OS-selected profile path
        // used by previous packaged clients. Explicit test profiles stay isolated.
        let dir = config
            .data_dir
            .as_ref()
            .map(|p| HSTRING::from(p.as_os_str()))
            .unwrap_or_default();
        let autoplay = config.autoplay;
        let (send, recv) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                let options = CoreWebView2EnvironmentOptions::default();
                if autoplay {
                    options.set_additional_browser_arguments(
                        "--autoplay-policy=no-user-gesture-required".to_owned(),
                    );
                }
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    &dir,
                    &ICoreWebView2EnvironmentOptions::from(options),
                    &handler,
                )
                .map_err(Into::into)
            }),
            Box::new(move |result, env| {
                let _ = send.send(result.and_then(|()| {
                    env.ok_or_else(|| {
                        ::windows::core::Error::from(::windows::Win32::Foundation::E_POINTER)
                    })
                }));
                Ok(())
            }),
        )?;
        let env = recv.recv()??;
        let (send, recv) = mpsc::channel();
        let hwnd = window.hwnd;
        let env_create = env.clone();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                env_create
                    .CreateCoreWebView2Controller(hwnd, &handler)
                    .map_err(Into::into)
            }),
            Box::new(move |result, c| {
                let _ = send.send(result.and_then(|()| {
                    c.ok_or_else(|| {
                        ::windows::core::Error::from(::windows::Win32::Foundation::E_POINTER)
                    })
                }));
                Ok(())
            }),
        )?;
        let controller = recv.recv()??;
        let view = match unsafe { controller.CoreWebView2() } {
            Ok(view) => view,
            Err(e) => {
                let _ = unsafe { controller.Close() };
                return Err(e.into());
            }
        };
        let mut this = Self {
            controller,
            view,
            window: Rc::downgrade(&window.state),
            tokens: vec![],
            devtools: config.devtools,
            _apartment: window.apartment.clone(),
        };
        let config = Rc::new(config);
        unsafe {
            let settings = this.view.Settings()?;
            settings.SetAreDevToolsEnabled(config.devtools)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsWebMessageEnabled(config.message.is_some())?;
            let c = config.clone();
            let mut token = 0;
            this.view.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let url = read_string(|p| args.Uri(p))?;
                        if !(c.navigation)(&url) {
                            args.SetCancel(true)?;
                        } else if let Some(load) = &c.page_load {
                            load(PageLoad::Started, &url);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            this.tokens.push((0, token));
            if let Some(events) = window.state.events.clone() {
                let id = window.id();
                let mut token = 0;
                this.controller.add_AcceleratorKeyPressed(
                    &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let mut key = 0;
                            args.VirtualKey(&mut key)?;
                            let key = match key {
                                0x74 => KeyCode::F5,
                                0x7b => KeyCode::F12,
                                _ => return Ok(()),
                            };
                            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                            args.KeyEventKind(&mut kind)?;
                            let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                            args.PhysicalKeyStatus(&mut status)?;
                            let down = matches!(
                                kind,
                                COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                                    | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                            );
                            // Take ownership of the accelerator so the page/browser doesn't also reload.
                            args.SetHandled(true)?;
                            if down && !status.WasKeyDown.as_bool() {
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
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                this.tokens.push((8, token));
            }

            let c = config.clone();
            let mut token = 0;
            this.view.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let url = read_string(|p| args.Uri(p))?;
                        if url != "about:blank" && !(c.navigation)(&url) {
                            args.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            this.tokens.push((7, token));
            let c = config.clone();
            let mut token = 0;
            this.view.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |view, _| {
                    if let (Some(view), Some(load)) = (view, &c.page_load) {
                        let url = read_string(|p| view.Source(p))?;
                        load(PageLoad::Finished, &url);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            this.tokens.push((1, token));
            let mut token = 0;
            let popup = config.popup.clone();
            this.view.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                        if let Some(callback) = &popup {
                            if let Ok(url) = read_string(|p| args.Uri(p)) {
                                callback(url);
                            }
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            this.tokens.push((2, token));
            let mut token = 0;
            this.view.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            this.tokens.push((3, token));
            let v4 = this.view.cast::<ICoreWebView2_4>()?;
            let mut token = 0;
            let download_handler = config.download.clone();
            v4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        if let Some(handler) = &download_handler {
                            let operation = args.DownloadOperation()?;
                            let url = read_string(|p| operation.Uri(p))?;
                            let mut path = PathBuf::from(read_string(|p| args.ResultFilePath(p))?);
                            if handler(url, &mut path) {
                                args.SetResultFilePath(&HSTRING::from(path.as_os_str()))?;
                            } else {
                                args.SetCancel(true)?;
                            }
                        } else {
                            args.SetCancel(true)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            this.tokens.push((4, token));
            if config.message.is_some() {
                let c = config.clone();
                let mut token = 0;
                this.view.add_WebMessageReceived(
                    &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let source = read_string(|p| args.Source(p))?;
                            if let Ok(message) = read_string(|p| args.TryGetWebMessageAsString(p)) {
                                deliver_message(&c, &source, message);
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                this.tokens.push((5, token));
                this.init(&config.bridge_script(
                    "window.chrome.webview.postMessage.bind(window.chrome.webview)",
                ))?;
            }
            if !config.protocols.is_empty() {
                for scheme in config.protocols.keys() {
                    this.view
                        .cast::<ICoreWebView2_22>()?
                        .AddWebResourceRequestedFilterWithRequestSourceKinds(
                            &HSTRING::from(format!("http://{scheme}.app/*")),
                            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                            COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                        )?;
                }
                let c = config.clone();
                let env = env.clone();
                let mut token = 0;
                this.view.add_WebResourceRequested(
                    &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            // Install a deny response before processing any fallible
                            // request metadata; a reserved origin never falls through.
                            let fallback = env.CreateWebResourceResponse(
                                None::<&::windows::Win32::System::Com::IStream>,
                                403,
                                &HSTRING::from("Forbidden"),
                                &HSTRING::from("Content-Type: text/plain"),
                            )?;
                            args.SetResponse(&fallback)?;
                            let request = args.Request()?;
                            let uri = read_string(|p| request.Uri(p))?;
                            let parsed = uri.parse::<http::Uri>().ok();
                            let respond = parsed
                                .as_ref()
                                .and_then(|u| u.authority())
                                .and_then(|a| a.as_str().strip_suffix(".app"))
                                .and_then(|scheme| c.protocols.get(scheme));
                            // Return a denial even when parsing/validation fails,
                            // never fall through to a network request.
                            let response = if let Some(respond) = respond {
                                let method = read_string(|p| request.Method(p))?;
                                let mut b =
                                    http::Request::builder().method(method.as_str()).uri(uri);
                                if let Ok(headers) = request.Headers() {
                                    let iter = headers.GetIterator()?;
                                    let mut has = BOOL(0);
                                    iter.HasCurrentHeader(&mut has)?;
                                    while has.as_bool() {
                                        let mut n = PWSTR::null();
                                        let mut v = PWSTR::null();
                                        iter.GetCurrentHeader(&mut n, &mut v)?;
                                        let n = CoTaskMemPWSTR::from(n).to_string();
                                        let v = CoTaskMemPWSTR::from(v).to_string();
                                        if let (Ok(n), Ok(v)) = (
                                            http::header::HeaderName::from_bytes(n.as_bytes()),
                                            http::HeaderValue::from_str(&v),
                                        ) {
                                            if let Some(h) = b.headers_mut() {
                                                h.append(n, v);
                                            }
                                        }
                                        iter.MoveNext(&mut has)?;
                                    }
                                }
                                match b.body(Vec::new()) {
                                    Ok(r)
                                        if matches!(
                                            *r.method(),
                                            http::Method::GET | http::Method::HEAD
                                        ) =>
                                    {
                                        respond(r)
                                    }
                                    _ => denied(),
                                }
                            } else {
                                denied()
                            };
                            let (parts, body) = response.into_parts();
                            let mut headers = String::new();
                            for (n, v) in &parts.headers {
                                if let Ok(v) = v.to_str() {
                                    headers.push_str(n.as_str());
                                    headers.push_str(": ");
                                    headers.push_str(v);
                                    headers.push_str("\r\n");
                                }
                            }
                            let stream = SHCreateMemStream(Some(body.as_ref()));
                            let native = env.CreateWebResourceResponse(
                                stream.as_ref(),
                                i32::from(parts.status.as_u16()),
                                &HSTRING::from(
                                    parts.status.canonical_reason().unwrap_or("Response"),
                                ),
                                &HSTRING::from(headers),
                            )?;
                            args.SetResponse(&native)?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                this.tokens.push((6, token));
            }
            for (script, owner_only) in &config.scripts {
                if *owner_only {
                    this.init(&format!("if(window.top===window){{{}\n}}", script))?;
                } else {
                    this.init(script)?;
                }
            }
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect)?;
            this.controller.SetBounds(rect)?;
            if let Some(bounds) = config.bounds {
                this.set_bounds(bounds)?;
            }
            this.controller.SetIsVisible(true)?;
            this.view.Navigate(&HSTRING::from(config.url.as_str()))?;
        }
        *window.state.controller.borrow_mut() = Some(this.controller.clone());
        if config.focused
            && unsafe { IsWindowVisible(hwnd).as_bool() && GetForegroundWindow() == hwnd }
        {
            let _ = this.focus();
        }
        Ok(this)
    }
    fn init(&self, script: &str) -> Result<()> {
        let view = self.view.clone();
        let text = HSTRING::from(script);
        AddScriptToExecuteOnDocumentCreatedCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                view.AddScriptToExecuteOnDocumentCreated(&text, &handler)
                    .map_err(Into::into)
            }),
            Box::new(|code, _| code),
        )?;
        Ok(())
    }
    pub fn evaluate_script(&self, script: &str) -> Result<()> {
        if script.contains('\0') {
            return Err("script contains NUL".into());
        }
        unsafe {
            self.view.ExecuteScript(
                &HSTRING::from(script),
                &ExecuteScriptCompletedHandler::create(Box::new(|code, _| code)),
            )?;
        }
        Ok(())
    }
    pub fn reload(&self) -> Result<()> {
        unsafe { self.view.Reload()? }
        Ok(())
    }
    pub fn focus(&self) -> Result<()> {
        unsafe {
            self.controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?
        }
        Ok(())
    }
    pub fn url(&self) -> Result<String> {
        Ok(read_string(|p| unsafe { self.view.Source(p) })?)
    }
    pub fn set_visible(&self, value: bool) -> Result<()> {
        unsafe { self.controller.SetIsVisible(value)? }
        Ok(())
    }
    pub fn set_bounds(&self, bounds: crate::Rect) -> Result<()> {
        if let Some(window) = self.window.upgrade() {
            window.explicit_bounds.set(true);
        }
        let x = bounds.position.x;
        let y = bounds.position.y;
        unsafe {
            self.controller.SetBounds(RECT {
                left: x,
                top: y,
                right: x.saturating_add(bounds.size.width.min(i32::MAX as u32) as i32),
                bottom: y.saturating_add(bounds.size.height.min(i32::MAX as u32) as i32),
            })?
        }
        Ok(())
    }
    pub fn open_devtools(&self) {
        if self.devtools {
            let _ = unsafe { self.view.OpenDevToolsWindow() };
        }
    }
}
impl Drop for WebView {
    fn drop(&mut self) {
        unsafe {
            for (kind, token) in self.tokens.drain(..).rev() {
                let _ = match kind {
                    0 => self.view.remove_NavigationStarting(token),
                    1 => self.view.remove_NavigationCompleted(token),
                    2 => self.view.remove_NewWindowRequested(token),
                    3 => self.view.remove_PermissionRequested(token),
                    4 => self
                        .view
                        .cast::<ICoreWebView2_4>()
                        .and_then(|v| v.remove_DownloadStarting(token)),
                    5 => self.view.remove_WebMessageReceived(token),
                    6 => self.view.remove_WebResourceRequested(token),
                    7 => self.view.remove_FrameNavigationStarting(token),
                    8 => self.controller.remove_AcceleratorKeyPressed(token),
                    _ => Ok(()),
                };
            }
            let _ = self.controller.Close();
            if let Some(window) = self.window.upgrade() {
                window.explicit_bounds.set(false);
                window.controller.borrow_mut().take();
            }
        }
    }
}

impl raw_window_handle::HasWindowHandle for DesktopWindow {
    fn window_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError>
    {
        let hwnd = std::num::NonZeroIsize::new(self.hwnd())
            .ok_or(raw_window_handle::HandleError::Unavailable)?;
        if self.state.destroyed.get() {
            return Err(raw_window_handle::HandleError::Unavailable);
        }
        let handle = raw_window_handle::Win32WindowHandle::new(hwnd);
        Ok(unsafe {
            raw_window_handle::WindowHandle::borrow_raw(raw_window_handle::RawWindowHandle::Win32(
                handle,
            ))
        })
    }
}
impl raw_window_handle::HasDisplayHandle for DesktopWindow {
    fn display_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError>
    {
        Ok(raw_window_handle::DisplayHandle::windows())
    }
}
