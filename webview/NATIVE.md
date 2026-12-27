# Direct native desktop host (experimental)

This feature replaces the window/event-loop and WebView wrapper in one isolated example. Linux uses GTK 3 and WebKitGTK 4.1 directly; Windows uses Win32 and WebView2 COM directly. It does not replace either system browser engine, GTK, or the Windows SDK. The existing Wry interface is unchanged and is still the default for production callers. The experiment deliberately excludes macOS.

```sh
cargo run --locked -p remakelive-webview --no-default-features --features native --example native_desktop
cargo test --locked -p remakelive-webview --no-default-features --features native
```

The smoke mode opens a disposable native window, serves the registered application scheme, runs JavaScript inside the real engine, and closes when the host receives the protected message. CI runs it under Xvfb on Linux and native WebView2 on Windows.

| Unique normal dependency package/version entries (including the root) | Legacy Wry | Native |
| --- | ---: | ---: |
| Linux x86_64 | 89 | 71 |
| Windows x86_64 MSVC | 37 | 24 |

Reproduce with `cargo tree --locked -p remakelive-webview --no-default-features --features <legacy-wry or native> --target <target> -e normal --prefix none --format '{p}'`, remove repeat markers and count unique lines. These are package graph reductions, not app build-time or RSS measurements. The full workspace lockfile still contains compatibility dependencies.

## Security and scope

Navigation and message source admission are explicit and default-denied. The top-frame bridge captures a random capability; raw subframe messages without the capability are rejected. Same-origin frames still have normal browser access to their parent; isolate untrusted content into a distinct origin and keep application RPC authorization in the caller. Linux does not provide sender-frame attribution for its script message signal. Custom protocol responses preserve headers and status; only GET and HEAD are supported. Windows maps app schemes to reserved HTTP origins, rejects non-app authorities and installs a deny response before handling request metadata. Popups, permissions and downloads are denied by design. Never use this prototype to load arbitrary privileged content.

## Remaining application acceptance gates

Before switching TikTools or removing the compatibility feature: migrate every caller; measure cold/incremental builds, process RSS and idle CPU on the same base; verify multi-window lifecycle, wake/user events, tray integration, owner/guest isolation, plugin popouts, clipboard, file dialogs/downloads, navigation/reload, WebView2 permissions and profile cleanup, native WebKit media/IME/accessibility and existing desktop integration tests. No claim of full Winit/Wry replacement in the production application is made until those gates pass.
