# Native desktop host

The window/event-loop and WebView wrapper are first-party: GTK 3 + WebKitGTK 4.1 on Linux, Win32 + WebView2 COM on Windows. There is no Winit or Wry fallback. The browser engines remain OS components. Linux and Windows are required CI targets. AppKit/WKWebView on macOS is a foundation checked only by a manually dispatched macOS 26 job; native parity is not yet certified.

```sh
cargo run --locked -p remakelive-webview --example native_desktop -- --smoke
cargo test --locked -p remakelive-webview
```

The application-facing contract retains the builder, custom scheme handlers, IPC, lifecycle, event proxy, native window IDs, keyboard shortcuts, visibility, resize, data directory and download admission. User-event dispatch is bounded per turn, GTK is driven by its own main context, and Win32 waits for native messages. The WebKit script-message signal lacks source-frame attribution, so the bridge captures a private top-frame capability. The caller still owns RPC authorization and separate-origin isolation. Pop-ups and permission requests are denied. Assets preserve response headers and status and are read-only. Windows maps registered app origins to reserved HTTP origins and installs a deny response before handling request metadata.

Test the entire application, not merely the sample, before shipping: main window startup/reload/recovery, plugin pop-outs and inline frames, owner/guest isolation, tray, menu and file downloads. Measure cold/incremental build times separately from package graph size.

## Initialization scripts

`initialization_script` / `with_owner_initialization_script` is for owner-only initialization. WebView2 injects document-created scripts into every frame, so the native host wraps that form with a top-frame guard. The compatible `with_initialization_script` keeps WebView2’s unchanged all-frame behavior on Windows and top-frame injection on Linux/macOS. Use `global_initialization_script` / `with_global_initialization_script` for scripts that rely on persistent global lexical declarations (`const`, `let`, `class`). Those scripts execute unchanged in all frames on every platform; do not place secrets or privileged operations in them. The IPC capability is separately injected only in the main frame and is still validated by the host.

## DevTools

Linux WebKitGTK views with developer tools enabled support **F12** and **Ctrl+Shift+I** with the web content focused, including standalone windows and embedded GTK containers. Disabled views cannot be opened through the native shortcut or the programmatic open method. Windows and macOS retain platform-specific inspector behavior.


## Release readiness and platform boundaries

- Linux desktop events use GTK logical allocations; explicit bounds also use GTK logical units. The compatibility type names alone do not imply device-pixel conversion.
- On macOS, WKWebView inspectability is opt-in and inspection is performed through Safari's Develop menu; there is no public native inspector-open API. The experimental custom data-directory option selects a nonpersistent store (not a persistent path). A custom download handler is rejected explicitly. Native behavior must be verified on an actual macOS runner before promising parity.
- Windows custom protocol filters require a WebView2 runtime supporting ICoreWebView2_22. Update the Evergreen runtime if the interface is unavailable.
- Application scheme names are restricted to the remake-/tiktools prefixes. No ambient local-file, FTP or arbitrary external schemes pass native admission.
- Linux script-message ingress binds the captured initial document URL to the private top-frame capability and checks both it and the current URI. Never enable privileged initialization scripts on arbitrary remote documents or rely solely on same-origin paths as a trust boundary.

### Release acceptance checklist

- [ ] Latest Linux and Windows native CI including focus, F12/keyboard, disabled inspector, bridge, background wake and multi-window lifecycle.
- [ ] Existing application profile survives restart; cookies, localStorage, downloads and clipboard work in the actual application.
- [ ] Test multiple isolated views, cross-origin navigation and subframe messages, delayed responses and custom-scheme status/headers.
- [ ] Actual Linux Wayland/X11 and Windows WebView2 desktop acceptance; macOS 26 smoke remains manual and experimental.
- [ ] TypeScript package build/test and installation from the packed tarball; update versioned examples and changelog before publishing.
- [ ] Document limitations rather than silently accepting unsupported options.
