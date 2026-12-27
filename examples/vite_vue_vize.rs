//! Vite/Vue/Vize native frontend with a real JSON-RPC bridge.
use remakelive_host::{
    rpc,
    webview::{
        self, http,
        native::{DesktopWindow, ViewConfig, WebView},
    },
    HostBuilder,
};
use std::{
    borrow::Cow,
    cell::{Cell, OnceCell},
    path::{Path, PathBuf},
    rc::Rc,
};
const DEV: &str = "http://127.0.0.1:5173/";
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dev = std::env::args().any(|a| a == "--dev");
    let smoke = std::env::args().any(|a| a == "--smoke");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/vite-vue-vize/dist");
    let root =
        if dev {
            None
        } else {
            Some(root.canonicalize().map_err(|_| {
                "Build the frontend first: cd examples/vite-vue-vize && bun run build"
            })?)
        };
    let root = Rc::new(root);
    let dir = std::env::temp_dir().join(format!("remake-vite-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let result = run(dev, smoke, root, dir.clone());
    let _ = std::fs::remove_dir_all(dir);
    result
}
fn run(
    dev: bool,
    smoke: bool,
    root: Rc<Option<PathBuf>>,
    dir: PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    let loop_url = if dev {
        DEV
    } else if cfg!(windows) {
        "http://remake-vite.app/"
    } else {
        "remake-vite://app/"
    };
    let window = Rc::new(DesktopWindow::new("Vue native host", 580, 420)?);
    let host = Rc::new(
        HostBuilder::new(())
            .command("echo", |_, params| async move {
                if params.as_str().is_some_and(|s| s.len() <= 256) {
                    Ok(params)
                } else {
                    Err("expected a short string".into())
                }
            })
            .build(),
    );
    let view = Rc::new(OnceCell::<WebView>::new());
    let weak = Rc::downgrade(&view);
    let weak_window = Rc::downgrade(&window);
    let seen = Rc::new(Cell::new(false));
    let completed = seen.clone();
    let runtime = Rc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?,
    );
    let app_origin = loop_url.to_owned();
    let message_origin = app_origin.clone();
    let config = ViewConfig::new(loop_url)
        .devtools(dev)
        .data_directory(dir)
        .allow_navigation(move |url| url == app_origin || url == format!("{app_origin}index.html"))
        .on_message(
            move |url| url == message_origin || url == format!("{message_origin}index.html"),
            move |request| {
                if request.body() == "open-devtools" && dev {
                    if let Some(cell) = weak.upgrade() {
                        if let Some(view) = cell.get() {
                            view.open_devtools();
                        }
                    }
                    return;
                }
                if request.body() == "vue-rendered" && smoke {
                    completed.set(true);
                    if let Some(window) = weak_window.upgrade() {
                        window.close();
                    }
                    return;
                }
                if request.body().len() > 1024 {
                    return;
                }
                let reply = runtime.block_on(rpc::handle(host.as_ref(), request.body().as_bytes()));
                if let Some(cell) = weak.upgrade() {
                    if let Some(view) = cell.get() {
                        let payload = serde_json::Value::String(reply.to_string());
                        let js = format!("window.__webview_on_message__?.({payload});");
                        if let Err(error) = view.evaluate_script(&js) {
                            eprintln!("{error}")
                        }
                    }
                }
            },
        )
        .protocol("remake-vite", move |request| {
            asset(root.as_deref(), request.uri().path())
        })?;
    view.set(webview::native::WebView::new(&window, config)?)
        .ok()
        .expect("first view");
    window.run();
    drop(view);
    drop(window);
    if smoke && !seen.get() {
        return Err("Vue did not render the Rust response".into());
    }
    Ok(())
}
fn asset(root: Option<&Path>, raw: &str) -> webview::native::AssetResponse {
    let result = (|| {
        let root = root?;
        let relative = if raw == "/" {
            "index.html"
        } else {
            raw.trim_start_matches('/')
        };
        let path = root.join(relative).canonicalize().ok()?;
        if !path.starts_with(root) || !path.is_file() {
            return None;
        }
        let mime = match path.extension()?.to_str()? {
            "html" => "text/html; charset=utf-8",
            "js" => "text/javascript",
            "css" => "text/css",
            "svg" => "image/svg+xml",
            _ => "application/octet-stream",
        };
        Some((mime, std::fs::read(path).ok()?))
    })();
    match result{
        Some((mime,body))=>http::Response::builder().header("content-type",mime).header("content-security-policy","default-src 'self'; script-src 'self'; style-src 'self'; object-src 'none'; base-uri 'none'").body(Cow::Owned(body)).unwrap(),
        None=>http::Response::builder().status(404).body(Cow::Borrowed(b"Not found" as &[u8])).unwrap()
    }
}
