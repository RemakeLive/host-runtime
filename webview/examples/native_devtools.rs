//! Native keyboard regression, run with Xvfb + xdotool on Linux.
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use gtk::{glib, prelude::*};
    use remakelive_webview::native::{http, DesktopWindow, ViewConfig, WebView};
    use std::{borrow::Cow, cell::Cell, rc::Rc, time::Duration};
    use webkit2gtk::{WebInspectorExt, WebViewExt};

    let args: Vec<_> = std::env::args().collect();
    let disabled = args.iter().any(|s| s == "--disabled");
    let shortcut = if args.iter().any(|s| s == "--ctrl-shift-i") {
        "ctrl+shift+i"
    } else {
        "F12"
    };
    let window = Rc::new(DesktopWindow::new("Host DevTools regression", 640, 420)?);
    let url = "remake-demo://app/";
    let view = WebView::new(
        &window,
        ViewConfig::new(url)
            .devtools(!disabled)
            .allow_navigation(move |u| u == url)
            .protocol("remake-demo", |_| {
                http::Response::new(Cow::Borrowed(
                    b"<html><input autofocus value='focused'></html>" as &[u8],
                ))
            })?,
    )?;
    let native = view.webview();
    let inspector = native.inspector().ok_or("missing inspector")?;
    let opened = Rc::new(Cell::new(false));
    let seen = opened.clone();
    inspector.connect_open_window(move |_| {
        seen.set(true);
        false
    });
    let seen = opened.clone();
    inspector.connect_attach(move |_| {
        seen.set(true);
        false
    });
    let done = Rc::new(Cell::new(false));
    let result = done.clone();
    let close = Rc::downgrade(&window);
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        native.grab_focus();
        let outcome = std::process::Command::new("xdotool")
            .args([
                "search",
                "--name",
                "^Host DevTools regression$",
                "windowfocus",
                "--sync",
                "key",
                "--clearmodifiers",
                shortcut,
            ])
            .status();
        result.set(outcome.is_ok_and(|status| status.success()));
        glib::timeout_add_local_once(Duration::from_secs(4), move || {
            if let Some(window) = close.upgrade() {
                window.close();
            }
        });
    });
    window.run();
    // The default inspector may attach or open separately depending on WebKit.
    let actual = opened.get() || inspector.web_view().is_some();
    inspector.close();
    if !done.get() || actual == disabled {
        return Err(format!(
            "shortcut {shortcut}: expected inspector {}, saw {actual}",
            !disabled
        )
        .into());
    }
    println!(
        "shortcut {shortcut}: inspector opened={actual}, enabled={}",
        !disabled
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn main() {}
