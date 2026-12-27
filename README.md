# RemakeLive Host

A Rust command registry with optional transports and a TypeScript client. An application owns its event loop, authorization, state and shutdown. No GUI dependency is required for the default build.

## Try the sample applications

- Run `cargo run --example browser --features http,websocket` and open the printed loopback URL. This echo demo checks Origin. Add session authentication and authorization before exposing application data.
- Run `cargo run --example headless --features stdio` and send one line such as `{"jsonrpc":"2.0","id":1,"method":"echo","params":"hello"}`.
- On Linux with GTK3 and WebKitGTK 4.1, run `cargo run --example desktop --features webview`. Only bridge trusted documents. Validate navigation and iframe access in your application.

## Embed

```toml
[dependencies]
remakelive-host = { git = "https://github.com/RemakeLive/host-runtime", tag = "v0.1.1", features = ["stdio"] }
```

Register async commands with `HostBuilder::new(state).command(name, handler).build()` or implement `Dispatch`. The protocol accepts individual JSON-RPC requests with string or numeric IDs. Use `rpc::serve` for bounded newline-delimited streams, `ipc` for connected pipes or Unix sockets in a private runtime directory, and `testkit` for in-process calls. For HTTP, supply an Axum router. Authorize before calling `websocket::upgrade`. Events are opt-in. Forward subscriber lag as `events::gap` so clients can refresh their state.

## Client

```sh
bun add https://github.com/RemakeLive/host-runtime/releases/download/v0.1.1/remakelive-host-0.1.1.tgz
```

```ts
import {createClient, createWebSocketTransport} from '@remakelive/host'
const transport = createWebSocketTransport({url: 'ws://' + location.host + '/ws'})
await transport.connect()
const client = createClient(transport)
console.log(await client.invoke('echo', 'hello'))
client.close()
```

For a WebView use `createWebViewTransport(window)` with native WebView IPC and deliver replies as JSON strings to `window.__webview_on_message__`. Vue 3 users can use `useHost` and `useHostEvent` from `@remakelive/host/vue` within an active effect scope. Each client owns its transport. Disconnect rejects pending calls without replay.

## Verify and package

Run `cargo test --locked --features ipc,stdio,http,websocket,testkit` and `cargo check --locked --all-features --all-targets`. Run `bun install --frozen-lockfile && bun run build && bun test && bun pm pack` to produce the client release.

## Mixed workspaces

When one workspace builds both graphical and headless binaries, depend on `remakelive-webview` directly in the desktop package. Enabling the convenience `webview` feature on the shared host unifies that feature across Cargo workspace members. The separate package keeps headless library tests independent of GTK and WebView engines.

## Native system tray (experimental)

`remakelive-native` owns a small StatusNotifierItem and flat DBusMenu adapter using the GIO/GLib ABI already required by GTK. It does not depend on `ksni`, `zbus`, or `tray-icon`. Menu actions carry IDs into the application's existing dispatcher; the application must treat session-bus activation as local UI intent, not privileged RPC. Pump the owning GLib context and keep the normal window reachable whenever `Tray::is_available()` is false. Watcher changes re-register asynchronously. A production Linux desktop uses its ordinary session bus and existing system libraries. Windows uses Shell_NotifyIconW and owns a small hidden top-level HWND to receive notification events and Explorer restarts. macOS uses an AppKit NSStatusItem and NSMenu on the main thread; the Show item restores the window. No tray-icon crate is needed by these adapters. The same TrayConfig, TrayEvent and availability API are used for all three. Native interactive tests are separate from protocol and model tests; Windows and macOS GUI behavior must be checked in their respective desktop sessions.

- Portable IPC tests: `cargo test --locked --features ipc,stdio,http,websocket,testkit --lib --test conformance`. `testkit::MemoryClient` runs the same bounded RPC framing on an in-memory duplex stream.
- OS-specific socket ownership/permissions: `cargo test --locked --features ipc --test native_ipc`. Keep this required on unrestricted Linux CI. A sandbox denying AF_UNIX cannot validate it.
- Native tray protocol: `cargo test --locked -p remakelive-native` and `bash scripts/test-native-bus.sh`. The latter starts an isolated Unix D-Bus session and tests registration, requests, host availability and watcher restarts. In environments denying AF_UNIX, use the explicit `--tcp` option for an ephemeral loopback-only test bus (requires compatible D-Bus confinement). Neither mode changes the production bus. Use a real KDE/GNOME session for final visual acceptance.

For a native Vue frontend with Vite and Vize, see [the complete example](examples/vite-vue-vize/README.md).
