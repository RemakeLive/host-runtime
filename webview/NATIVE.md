# Native desktop host

The window/event-loop and WebView wrapper are first-party: GTK 3 + WebKitGTK 4.1 on Linux, Win32 + WebView2 COM on Windows. There is no Winit or Wry fallback. The browser engines remain OS components. Linux and Windows are required CI targets. AppKit/WKWebView on macOS is a foundation checked only by a manually dispatched macOS 26 job; native parity is not yet certified.

```sh
cargo run --locked -p remakelive-webview --example native_desktop -- --smoke
cargo test --locked -p remakelive-webview
```

The application-facing contract retains the builder, custom scheme handlers, IPC, lifecycle, event proxy, native window IDs, keyboard shortcuts, visibility, resize, data directory and download admission. User-event dispatch is bounded per turn, GTK is driven by its own main context, and Win32 waits for native messages. The WebKit script-message signal lacks source-frame attribution, so the bridge captures a private top-frame capability. The caller still owns RPC authorization and separate-origin isolation. Pop-ups and permission requests are denied. Assets preserve response headers and status and are read-only. Windows maps registered app origins to reserved HTTP origins and installs a deny response before handling request metadata.

Test the entire application, not merely the sample, before shipping: main window startup/reload/recovery, plugin pop-outs and inline frames, owner/guest isolation, tray, menu and file downloads. Measure cold/incremental build times separately from package graph size.
