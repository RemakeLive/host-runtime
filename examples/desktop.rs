#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use gtk::prelude::*;
    use remakelive_host::{
        rpc,
        webview::{self, gtk3 as gtk, wry},
        HostBuilder,
    };
    use std::{cell::OnceCell, rc::Rc};

    gtk::init()?;
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_default_size(480, 240);
    window.set_title("Host echo");
    let host = Rc::new(
        HostBuilder::new(())
            .command("echo", |_, params| async move { Ok(params) })
            .build(),
    );
    let view = Rc::new(OnceCell::<wry::WebView>::new());
    let weak = Rc::downgrade(&view);
    let builder = wry::WebViewBuilder::new()
        .with_html(r#"<button onclick="send()">Send to Rust</button><pre id="out"></pre>
<script>
let id = 0;
window.__webview_on_message__ = raw => document.getElementById('out').textContent = JSON.parse(raw).result;
function send() { window.ipc.postMessage(JSON.stringify({jsonrpc:"2.0",id:++id,method:"echo",params:"Hello from WebView"})); }
send();
</script>"#)
        .with_navigation_handler(|url| url == "about:blank");
    let builder = webview::bridge(builder, move |message| {
        if message.len() > 65536 {
            return;
        }
        let host = host.clone();
        let weak = weak.clone();
        let message = message.to_owned();
        gtk::glib::MainContext::default().spawn_local(async move {
            let reply = rpc::handle(host.as_ref(), message.as_bytes()).await;
            if let Some(view) = weak.upgrade() {
                if let Some(view) = view.get() {
                    let raw = serde_json::Value::String(reply.to_string());
                    if let Err(error) =
                        view.evaluate_script(&format!("window.__webview_on_message__({raw})"))
                    {
                        eprintln!("{error}");
                    } else {
                        println!("{reply}");
                    }
                }
            }
        });
    });
    view.set(webview::gtk(builder, &window)?)
        .ok()
        .expect("first view");
    window.connect_destroy(|_| gtk::main_quit());
    window.show_all();
    gtk::main();
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn main() {
    println!("Use webview::child with a native window handle on this platform.");
}
