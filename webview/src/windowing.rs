//! Native UI dispatch. This is the small application-facing window contract,
//! not a general-purpose windowing library. UI events are queued so native
//! callbacks never re-enter the application's mutable event handler.
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Instant,
};
pub mod dpi {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct PhysicalSize<T> {
        pub width: T,
        pub height: T,
    }
    impl<T> PhysicalSize<T> {
        pub fn new(width: T, height: T) -> Self {
            Self { width, height }
        }
    }
    pub type LogicalSize<T> = PhysicalSize<T>;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct PhysicalPosition<T> {
        pub x: T,
        pub y: T,
    }
    impl<T> PhysicalPosition<T> {
        pub fn new(x: T, y: T) -> Self {
            Self { x, y }
        }
    }
    pub type LogicalPosition<T> = PhysicalPosition<T>;
}
pub mod keyboard {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum KeyCode {
        F5,
        F12,
        Other,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum PhysicalKey {
        Code(KeyCode),
    }
}
pub mod event {
    use super::{dpi::PhysicalSize, keyboard::PhysicalKey};
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ElementState {
        Pressed,
        Released,
    }
    #[derive(Clone, Copy, Debug)]
    pub struct KeyEvent {
        pub state: ElementState,
        pub repeat: bool,
        pub physical_key: PhysicalKey,
    }
    #[derive(Clone, Copy, Debug)]
    pub enum WindowEvent {
        CloseRequested,
        Destroyed,
        Resized(PhysicalSize<u32>),
        Focused(bool),
        KeyboardInput { event: KeyEvent },
        Other,
    }
}
pub mod window {
    use super::dpi::LogicalSize;
    pub use crate::native::DesktopWindow as Window;
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct WindowId(pub(crate) u64);
    impl From<u64> for WindowId {
        fn from(id: u64) -> Self {
            Self(id)
        }
    }
    #[derive(Clone)]
    pub struct Icon {
        pub(crate) rgba: Vec<u8>,
        pub(crate) width: u32,
        pub(crate) height: u32,
    }
    impl Icon {
        pub fn from_rgba(rgba: Vec<u8>, width: u32, height: u32) -> crate::native::Result<Self> {
            if width == 0
                || height == 0
                || (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    != Some(rgba.len())
            {
                return Err("invalid window icon".into());
            }
            Ok(Self {
                rgba,
                width,
                height,
            })
        }
    }
    pub struct WindowAttributes {
        pub(crate) title: String,
        pub(crate) size: LogicalSize<u32>,
        pub(crate) min: Option<LogicalSize<u32>>,
        pub(crate) resizable: bool,
        pub(crate) visible: bool,
        pub(crate) icon: Option<Icon>,
    }
    impl Default for WindowAttributes {
        fn default() -> Self {
            Self {
                title: String::new(),
                size: LogicalSize::new(800, 600),
                min: None,
                resizable: true,
                visible: true,
                icon: None,
            }
        }
    }
    impl WindowAttributes {
        pub fn with_title(mut self, title: impl Into<String>) -> Self {
            self.title = title.into();
            self
        }
        pub fn with_inner_size(mut self, size: LogicalSize<u32>) -> Self {
            self.size = size;
            self
        }
        pub fn with_min_inner_size(mut self, size: LogicalSize<u32>) -> Self {
            self.min = Some(size);
            self
        }
        pub fn with_resizable(mut self, value: bool) -> Self {
            self.resizable = value;
            self
        }
        pub fn with_visible(mut self, value: bool) -> Self {
            self.visible = value;
            self
        }
        pub fn with_window_icon(mut self, value: Option<Icon>) -> Self {
            self.icon = value;
            self
        }
    }
}
pub(crate) type NativeEvents = Rc<RefCell<VecDeque<(window::WindowId, event::WindowEvent)>>>;
pub mod application {
    use super::{event::WindowEvent, event_loop::ActiveEventLoop, window::WindowId};
    pub trait ApplicationHandler<T = ()> {
        fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}
        fn window_event(
            &mut self,
            _event_loop: &ActiveEventLoop,
            _id: WindowId,
            _event: WindowEvent,
        ) {
        }
        fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: T) {}
        fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {}
    }
}
pub mod event_loop {
    use super::*;
    use super::{
        application::ApplicationHandler,
        window::{Window, WindowAttributes},
    };
    #[derive(Clone, Copy, Debug)]
    pub enum ControlFlow {
        Wait,
        WaitUntil(Instant),
        Poll,
    }
    #[derive(Debug)]
    pub struct EventLoopClosed<T>(pub T);
    impl<T> std::fmt::Display for EventLoopClosed<T> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("native UI loop closed")
        }
    }
    impl<T: std::fmt::Debug> std::error::Error for EventLoopClosed<T> {}
    pub struct EventLoopProxy<T> {
        sender: mpsc::Sender<T>,
        alive: Arc<AtomicBool>,
        wake: crate::windowing::Wake,
    }
    impl<T> Clone for EventLoopProxy<T> {
        fn clone(&self) -> Self {
            Self {
                sender: self.sender.clone(),
                alive: self.alive.clone(),
                wake: self.wake.clone(),
            }
        }
    }
    impl<T> EventLoopProxy<T> {
        pub fn send_event(&self, event: T) -> Result<(), EventLoopClosed<T>> {
            if !self.alive.load(Ordering::Acquire) {
                return Err(EventLoopClosed(event));
            }
            self.sender.send(event).map_err(|e| EventLoopClosed(e.0))?;
            self.wake.wake();
            Ok(())
        }
    }
    pub struct ActiveEventLoop {
        flow: Cell<ControlFlow>,
        exit: Cell<bool>,
        events: NativeEvents,
    }
    impl ActiveEventLoop {
        pub fn set_control_flow(&self, flow: ControlFlow) {
            self.flow.set(flow)
        }
        pub fn exit(&self) {
            self.exit.set(true)
        }
        pub fn create_window(&self, attrs: WindowAttributes) -> crate::native::Result<Window> {
            Window::from_attributes(attrs, self.events.clone())
        }
    }
    pub struct EventLoop<T> {
        proxy: EventLoopProxy<T>,
        rx: mpsc::Receiver<T>,
        active: ActiveEventLoop,
    }
    pub struct EventLoopBuilder<T>(std::marker::PhantomData<T>);
    impl<T: 'static> EventLoopBuilder<T> {
        pub fn with_any_thread(&mut self, _: bool) -> &mut Self {
            self
        }
        pub fn build(&mut self) -> crate::native::Result<EventLoop<T>> {
            EventLoop::build()
        }
    }
    impl EventLoop<()> {
        pub fn new() -> crate::native::Result<Self> {
            Self::build()
        }
    }
    impl<T: 'static> EventLoop<T> {
        pub fn with_user_event() -> EventLoopBuilder<T> {
            EventLoopBuilder(std::marker::PhantomData)
        }
        fn build() -> crate::native::Result<Self> {
            let wake = Wake::new()?;
            let (sender, rx) = mpsc::channel();
            Ok(Self {
                proxy: EventLoopProxy {
                    sender,
                    alive: Arc::new(AtomicBool::new(true)),
                    wake,
                },
                rx,
                active: ActiveEventLoop {
                    flow: Cell::new(ControlFlow::Wait),
                    exit: Cell::new(false),
                    events: Rc::new(RefCell::new(VecDeque::new())),
                },
            })
        }
        pub fn create_proxy(&self) -> EventLoopProxy<T> {
            self.proxy.clone()
        }
        pub fn run_app(self, app: &mut impl ApplicationHandler<T>) -> crate::native::Result<()> {
            let a = &self.active;
            app.resumed(a);
            while !a.exit.get() {
                // Bound dispatch so a sustained producer cannot starve GTK/Win32.
                for _ in 0..256 {
                    let Ok(event) = self.rx.try_recv() else { break };
                    app.user_event(a, event);
                    if a.exit.get() {
                        break;
                    }
                }
                if a.exit.get() {
                    break;
                }
                for _ in 0..256 {
                    let event = a.events.borrow_mut().pop_front();
                    let Some((id, event)) = event else { break };
                    app.window_event(a, id, event);
                    if a.exit.get() {
                        break;
                    }
                }
                if a.exit.get() {
                    break;
                }
                app.about_to_wait(a);
                if a.exit.get() {
                    break;
                }
                // A new user event may arrive during about_to_wait. Deliver it
                // before sleeping; a concurrently posted native wake remains set.
                if let Ok(event) = self.rx.try_recv() {
                    app.user_event(a, event);
                    if !a.exit.get() && !self.proxy.wake.wait_and_continue(ControlFlow::Poll) {
                        a.exit.set(true);
                    }
                    continue;
                }
                if !a.events.borrow().is_empty() {
                    if !self.proxy.wake.wait_and_continue(ControlFlow::Poll) {
                        a.exit.set(true);
                    }
                    continue;
                }
                if !self.proxy.wake.wait_and_continue(a.flow.get()) {
                    break;
                }
            }
            Ok(())
        }
    }
    impl<T> Drop for EventLoop<T> {
        fn drop(&mut self) {
            self.proxy.alive.store(false, Ordering::Release)
        }
    }
}
#[cfg(target_os = "linux")]
fn gtk_timeout(remaining: std::time::Duration) -> std::time::Duration {
    // glib 0.18 casts whole milliseconds to guint. Round up so the final
    // fraction cannot become a ready source, and split very distant deadlines
    // into bounded waits. WaitUntil keeps the original absolute deadline.
    let millis = remaining.as_nanos().div_ceil(1_000_000);
    std::time::Duration::from_millis(millis.min(u128::from(u32::MAX)) as u64)
}

#[cfg(target_os = "linux")]
#[derive(Clone)]
struct Wake(gtk::glib::MainContext, Arc<AtomicBool>);
#[cfg(target_os = "linux")]
impl Wake {
    fn new() -> crate::native::Result<Self> {
        if !gtk::is_initialized() {
            gtk::init()?
        }
        if !gtk::is_initialized_main_thread() {
            return Err("GTK UI thread required".into());
        }
        Ok(Self(
            gtk::glib::MainContext::default(),
            Arc::new(AtomicBool::new(false)),
        ))
    }
    fn wake(&self) {
        if self.1.swap(true, Ordering::AcqRel) {
            return;
        }
        let pending = self.1.clone();
        let source = gtk::glib::idle_source_new(None, gtk::glib::Priority::DEFAULT, move || {
            pending.store(false, Ordering::Release);
            gtk::glib::ControlFlow::Break
        });
        source.attach(Some(&self.0));
    }
    fn wait(&self, flow: event_loop::ControlFlow) {
        use event_loop::ControlFlow::*;
        // The timeout belongs to this context, not a global polling loop.
        let timer = match flow {
            WaitUntil(deadline) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    self.0.iteration(false);
                    return;
                }
                let source = gtk::glib::timeout_source_new(
                    gtk_timeout(remaining),
                    None,
                    gtk::glib::Priority::DEFAULT,
                    || gtk::glib::ControlFlow::Break,
                );
                source.attach(Some(&self.0));
                Some(source)
            }
            _ => None,
        };
        self.0.iteration(!matches!(flow, Poll));
        if let Some(timer) = timer {
            timer.destroy()
        }
        for _ in 0..64 {
            if !self.0.pending() {
                break;
            }
            self.0.iteration(false);
        }
    }
}
#[cfg(windows)]
#[derive(Clone)]
struct Wake(Arc<std::os::windows::io::OwnedHandle>);
#[cfg(windows)]
#[allow(unsafe_code)]
impl Wake {
    fn new() -> crate::native::Result<Self> {
        use std::os::windows::io::FromRawHandle;
        unsafe {
            use ::windows::{core::PCWSTR, Win32::System::Threading::CreateEventW};
            let event = CreateEventW(None, false, false, PCWSTR::null())?;
            Ok(Self(Arc::new(
                std::os::windows::io::OwnedHandle::from_raw_handle(event.0),
            )))
        }
    }
    fn wake(&self) {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            use ::windows::Win32::{Foundation::HANDLE, System::Threading::SetEvent};
            let _ = SetEvent(HANDLE(self.0.as_raw_handle()));
        }
    }
    fn wait_and_continue(&self, flow: event_loop::ControlFlow) -> bool {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            use ::windows::Win32::{
                Foundation::{HANDLE, WAIT_FAILED},
                UI::WindowsAndMessaging::*,
            };
            let timeout = match flow {
                event_loop::ControlFlow::Poll => 0,
                event_loop::ControlFlow::Wait => u32::MAX,
                event_loop::ControlFlow::WaitUntil(d) => {
                    d.saturating_duration_since(Instant::now())
                        .as_millis()
                        .min(u128::from(u32::MAX - 1)) as u32
                }
            };
            // An auto-reset event coalesces producer notifications without
            // filling the Win32 thread message queue or losing a wake.
            if MsgWaitForMultipleObjectsEx(
                Some(&[HANDLE(self.0.as_raw_handle())]),
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            ) == WAIT_FAILED
            {
                return false;
            }
            let mut msg = MSG::default();
            for _ in 0..256 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                if msg.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            true
        }
    }
}
#[cfg(not(windows))]
impl Wake {
    fn wait_and_continue(&self, flow: event_loop::ControlFlow) -> bool {
        self.wait(flow);
        true
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct Wake;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
impl Wake {
    fn new() -> crate::native::Result<Self> {
        use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
        let mtm = objc2::MainThreadMarker::new().ok_or("AppKit main thread required")?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        app.finishLaunching();
        Ok(Self)
    }
    fn wake(&self) {
        dispatch2::DispatchQueue::main().exec_async(||{
            use objc2_app_kit::{NSApplication,NSEvent,NSEventType,NSEventModifierFlags};
            use objc2_foundation::NSPoint;
            let mtm=objc2::MainThreadMarker::new().expect("main dispatch queue");let app=NSApplication::sharedApplication(mtm);
            if let Some(event)=NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(NSEventType::ApplicationDefined,NSPoint::new(0.,0.),NSEventModifierFlags::empty(),0.,0,None,0,0,0){app.postEvent_atStart(&event,false);}
        });
    }
    fn wait(&self, flow: event_loop::ControlFlow) {
        objc2::rc::autoreleasepool(|_| {
            use objc2_app_kit::{NSApplication, NSEventMask};
            use objc2_foundation::{NSDate, NSDefaultRunLoopMode};
            let mtm = objc2::MainThreadMarker::new().expect("AppKit event thread");
            let app = NSApplication::sharedApplication(mtm);
            let date = match flow {
                event_loop::ControlFlow::Poll => NSDate::distantPast(),
                event_loop::ControlFlow::Wait => NSDate::distantFuture(),
                event_loop::ControlFlow::WaitUntil(d) => NSDate::dateWithTimeIntervalSinceNow(
                    d.saturating_duration_since(Instant::now()).as_secs_f64(),
                ),
            };
            if let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&date),
                unsafe { NSDefaultRunLoopMode },
                true,
            ) {
                app.sendEvent(&event);
            }
        });
    }
}

#[cfg(all(test, target_os = "linux"))]
mod gtk_wait_tests {
    use super::{event_loop::ControlFlow, gtk_timeout, Wake};
    use std::time::{Duration, Instant};

    #[test]
    fn timeout_rounds_up_without_wrapping_the_glib_interval() {
        let ms = Duration::from_millis(1);
        let ns = Duration::from_nanos(1);
        let limit = Duration::from_millis(u64::from(u32::MAX));
        assert_eq!(gtk_timeout(Duration::ZERO), Duration::ZERO);
        assert_eq!(gtk_timeout(ns), ms);
        assert_eq!(gtk_timeout(ms), ms);
        assert_eq!(gtk_timeout(ms + ns), ms * 2);
        assert_eq!(gtk_timeout(limit), limit);
        assert_eq!(gtk_timeout(limit + ms), limit);
        assert_eq!(gtk_timeout(Duration::MAX), limit);
    }

    #[test]
    fn isolated_context_does_not_spin_near_a_deadline() {
        // A private GLib context has no GTK window traffic and needs no display.
        let wake = Wake(gtk::glib::MainContext::new(), Default::default());
        for micros in [750, 10_750] {
            let deadline = Instant::now() + Duration::from_micros(micros);
            let mut remaining = Vec::new();
            loop {
                wake.wait(ControlFlow::WaitUntil(deadline));
                let left = deadline.saturating_duration_since(Instant::now());
                remaining.push(left);
                assert!(remaining.len() < 15, "remaining per wake: {remaining:?}");
                if left.is_zero() {
                    break;
                }
            }
            eprintln!("wait {micros} us, remaining per wake: {remaining:?}");
        }
    }
}
