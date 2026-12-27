#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use remakelive_host::{
        rpc,
        webview::{
            http,
            native::{DesktopWindow, ViewConfig, WebView},
        },
        HostBuilder,
    };
    use std::{borrow::Cow, cell::OnceCell, rc::Rc};
    let window = DesktopWindow::new("Host echo", 480, 240)?;
    let host = Rc::new(
        HostBuilder::new(())
            .command("echo", |_, params| async move { Ok(params) })
            .build(),
    );
    let view = Rc::new(OnceCell::<WebView>::new());
    let weak = Rc::downgrade(&view);
    let url = if cfg!(windows) {
        "http://remake-example.app/index.html"
    } else {
        "remake-example://app/index.html"
    };
    let dir = std::env::temp_dir().join(format!("remake-host-echo-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let config=ViewConfig::new(url).data_directory(dir.clone()).allow_navigation(move|u|u==url)
      .on_message(move|u|u==url,move|request|{
        let reply=tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(rpc::handle(host.as_ref(),request.body().as_bytes()));
        if let Some(view)=weak.upgrade().and_then(|cell|cell.get().map(|v|v.evaluate_script(&format!("document.getElementById('out').textContent={}",serde_json::Value::String(reply.to_string()))))) {let _=view;}
      }).protocol("remake-example",|_|http::Response::builder().header("content-type","text/html").body(Cow::Borrowed(br#"<button onclick="window.ipc.postMessage(JSON.stringify({jsonrpc:'2.0',id:1,method:'echo',params:'Hello'}))">Send to Rust</button><pre id=out></pre>"# as &[u8])).unwrap())?;
    view.set(WebView::new(&window, config)?)
        .ok()
        .expect("first view");
    window.run();
    drop(view);
    drop(window);
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn main() {
    eprintln!("Native desktop only")
}
