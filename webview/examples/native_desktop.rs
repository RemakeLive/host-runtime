use remakelive_webview::native::{http, DesktopWindow, ViewConfig, WebView};
use std::{borrow::Cow, cell::Cell, rc::Rc};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let dir = std::env::temp_dir().join(format!("remake-native-example-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let result = run(smoke, dir.clone());
    let _ = std::fs::remove_dir_all(dir);
    result
}

fn run(smoke: bool, dir: std::path::PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let window = Rc::new(DesktopWindow::new("Remake native host", 640, 420)?);
    let seen = Rc::new(Cell::new(false));
    let done = seen.clone();
    let weak_window = Rc::downgrade(&window);
    let url = if cfg!(windows) {
        "http://remake-demo.app/index.html"
    } else {
        "remake-demo://app/index.html"
    };
    let config = ViewConfig::new(url)
        .data_directory(dir)
        .global_initialization_script("const HOST_CONFIG = { ready: true };")
        .global_initialization_script("window.hostReady = HOST_CONFIG.ready;")
        .allow_navigation(move |u| u == url)
        .on_message(move |u| u == url, move |message| {
            if message.body() == "native-ready" {
                done.set(true);
                if smoke {
                    if let Some(window) = weak_window.upgrade() { window.close(); }
                }
            }
        })
        .protocol("remake-demo", |_| http::Response::builder()
            .header("content-type","text/html; charset=utf-8")
            .header("content-security-policy","default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'")
            .body(Cow::Borrowed(b"<!doctype html><meta charset=utf-8><title>Native host</title><h1>Native WebView</h1><button onclick='window.ipc.postMessage(\"native-ready\")'>Ping host</button><script>if(window.hostReady)window.ipc.postMessage('native-ready')</script>" as &[u8])).unwrap())?;
    let view = WebView::new(&window, config)?;
    window.run();
    drop(view);
    drop(window);
    if smoke && !seen.get() {
        return Err("native bridge did not complete".into());
    }
    Ok(())
}
