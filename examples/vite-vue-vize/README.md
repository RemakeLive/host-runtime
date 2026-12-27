# Vite + Vue + Vize native desktop

A minimal Vue app built by Vize's Vite plugin. Rust handles JSON-RPC over the native WebView IPC bridge. One echo command is exposed, with a small input limit.

## Development

```sh
cd examples/vite-vue-vize
bun install --frozen-lockfile
bun run dev
```

From the repository root in another terminal:

```sh
cargo run --locked --features webview --example vite_vue_vize -- --dev
```

Only the loopback Vite origin is allowed. The Vite server must be running. The Open DevTools button opens the native WebKit inspector or WebView2 DevTools in development mode.

## Packaged assets

```sh
cd examples/vite-vue-vize
bun run check
bun run build
cd ../..
cargo run --locked --features webview --example vite_vue_vize
```

The built files are served through a private native app scheme, without starting an HTTP server. The example uses a disposable browser profile, and denies any file outside the dist directory. Use `--smoke` to close after Vue renders the real Rust echo response.

Linux requires GTK 3 and WebKitGTK 4.1 development packages; Windows requires WebView2. macOS uses the experimental AppKit/WKWebView backend (manual CI only).
