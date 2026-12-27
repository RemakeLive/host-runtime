use remakelive_webview::windowing::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
};
use std::time::{Duration, Instant};
struct App {
    proxy: EventLoopProxy<u8>,
    first: Option<Window>,
    second: Option<Window>,
    received: bool,
    closed: bool,
    first_id: Option<WindowId>,
    destroyed: bool,
    deadline: Instant,
}
impl ApplicationHandler<u8> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.first = Some(
            event_loop
                .create_window(Window::default_attributes().with_title("First"))
                .unwrap(),
        );
        self.first_id = self.first.as_ref().map(|w| w.id());
        self.second = Some(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("Second")
                        .with_inner_size(remakelive_webview::dpi::LogicalSize::new(480, 320))
                        .with_visible(false),
                )
                .unwrap(),
        );
        #[cfg(windows)]
        assert_eq!(
            self.second.as_ref().unwrap().inner_size(),
            remakelive_webview::dpi::PhysicalSize::new(480, 320)
        );
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            // Keep the user-event queue busy while a native close is pending.
            proxy.send_event(7).unwrap();
            for _ in 0..20_000 {
                if proxy.send_event(8).is_err() {
                    break;
                }
            }
        });
    }
    fn user_event(&mut self, _: &ActiveEventLoop, event: u8) {
        if event == 7 {
            self.received = true;
            self.first.as_ref().unwrap().close();
        } else {
            assert_eq!(event, 8);
        }
    }
    fn window_event(&mut self, _: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::Destroyed) && self.first_id == Some(id) {
            self.destroyed = true;
        }
        if matches!(event, WindowEvent::CloseRequested)
            && self.first.as_ref().is_some_and(|w| w.id() == id)
        {
            drop(self.first.take());
            self.closed = true;
        }
    }
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.closed && self.destroyed {
            assert!(self.received && self.second.is_some());
            drop(self.second.take());
            event_loop.exit();
        } else if Instant::now() >= self.deadline {
            event_loop.exit()
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.deadline));
        }
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let event_loop = EventLoop::with_user_event().build()?;
    let mut app = App {
        proxy: event_loop.create_proxy(),
        first: None,
        second: None,
        received: false,
        closed: false,
        first_id: None,
        destroyed: false,
        deadline: Instant::now() + Duration::from_secs(5),
    };
    event_loop.run_app(&mut app)?;
    assert!(
        app.received && app.closed && app.destroyed,
        "native close/wake did not complete"
    );
    Ok(())
}
