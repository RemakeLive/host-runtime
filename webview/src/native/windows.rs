//! Direct Win32 and WebView2 host, all COM and HWND operations on the UI STA.
#![allow(unsafe_code)]
use super::*;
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
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, CoTaskMemPWSTR,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DownloadStartingEventHandler, ExecuteScriptCompletedHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler,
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
    controller: RefCell<Option<ICoreWebView2Controller>>,
}
pub struct DesktopWindow {
    hwnd: HWND,
    class: HSTRING,
    instance: HINSTANCE,
    state: Rc<WindowState>,
    apartment: Rc<Apartment>,
    _thread: PhantomData<Rc<()>>,
}
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);
impl DesktopWindow {
    pub fn new(title: &str, width: i32, height: i32) -> Result<Self> {
        let apartment = Rc::new(Apartment::new()?);
        let class = HSTRING::from(format!(
            "RemakeNativeWindow-{}-{}",
            std::process::id(),
            NEXT_WINDOW.fetch_add(1, Ordering::Relaxed)
        ));
        let title = HSTRING::from(title);
        let state = Rc::new(WindowState {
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
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                &class,
                &title,
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width.max(1),
                height.max(1),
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
            Ok(Self {
                hwnd,
                class,
                instance,
                state,
                apartment,
                _thread: PhantomData,
            })
        }
    }
    pub fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
        }
    }
    pub fn close(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    pub fn run(&self) {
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
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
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
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    PostQuitMessage(0);
                    return LRESULT(0);
                }
                WM_SIZE => {
                    if let Ok(c) = state.controller.try_borrow() {
                        if let Some(c) = c.as_ref() {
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
    _apartment: Rc<Apartment>,
}
impl WebView {
    pub fn new(window: &DesktopWindow, mut config: ViewConfig) -> Result<Self> {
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
        let dir = config
            .data_dir
            .as_ref()
            .ok_or("Windows WebView requires an explicit data directory")?;
        let dir = HSTRING::from(dir.as_os_str());
        let (send, recv) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &dir, None, &handler)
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
            this.view.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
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
            v4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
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
                    this.view.AddWebResourceRequestedFilter(
                        &HSTRING::from(format!("http://{scheme}.app/*")),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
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
            for script in &config.scripts {
                this.init(&format!("if(window.top===window){{{script}\n}}"))?;
            }
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect)?;
            this.controller.SetBounds(rect)?;
            this.controller.SetIsVisible(true)?;
            this.view.Navigate(&HSTRING::from(config.url.as_str()))?;
        }
        *window.state.controller.borrow_mut() = Some(this.controller.clone());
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
    pub fn reload(&self) {
        let _ = unsafe { self.view.Reload() };
    }
    pub fn focus(&self) {
        let _ = unsafe {
            self.controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        };
    }
    pub fn open_devtools(&self) {
        let _ = unsafe { self.view.OpenDevToolsWindow() };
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
                    _ => Ok(()),
                };
            }
            let _ = self.controller.Close();
            if let Some(window) = self.window.upgrade() {
                window.controller.borrow_mut().take();
            }
        }
    }
}
