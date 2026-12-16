#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use gtk::prelude::*;
    gtk::init()?;
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    let builder = wry::WebViewBuilder::new()
        .with_html(r#"<button onclick="ipc.postMessage('hello')">Send to Rust</button>"#)
        .with_navigation_handler(|url| url == "about:blank");
    let builder = remakelive_host::webview::bridge(builder, |message| println!("{message}"));
    let _view = remakelive_host::webview::gtk(builder, &window)?;
    window.connect_destroy(|_| gtk::main_quit());
    window.show_all();
    gtk::main();
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn main() {
    println!("Use webview::child with a native window handle on this platform.");
}
