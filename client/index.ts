import type { ControlTransport } from './transport.js';
export type { ControlTransport };
export * from './websocket.js';

type Receive = (raw: string) => void;
declare global {
  interface Window extends Bridge {}
}
export interface Bridge {
  ipc?: {postMessage(message: string): void};
  __webview_on_message__?: Receive;
}
export function createWebViewTransport(
  target: Bridge,
  setup?: (receive: Receive) => () => void,
): ControlTransport {
  let attached: Receive | undefined;
  let cleanup: (() => void) | undefined;
  return {
    send(message) {
      if (!target.ipc) throw new Error('WebView IPC unavailable');
      target.ipc.postMessage(message);
    },
    attach(receive) {
      cleanup?.();
      target.__webview_on_message__ = attached = receive;
      cleanup = setup?.(receive);
    },
    detach() {
      if (target.__webview_on_message__ === attached) target.__webview_on_message__ = undefined;
      cleanup?.();
      cleanup = attached = undefined;
    },
  };
}

// A replacement client may receive replies for an older client on the same
// WebView bridge. IDs must be unique across clients, not just within a client.
let nextRequestId = 0;
export function createClient(transport: ControlTransport, timeout = 15000) {
  let closed = false;
  const pending = new Map<number, (error?: Error, data?: unknown) => void>();
  const topics = new Map<string, Set<(data: unknown) => void>>();
  function rejectAll(reason: string) {
    for (const finish of pending.values()) finish(new Error(reason));
  }
  // A preconnected transport may flush its bounded startup queue during attach.
  let attaching = true;
  function emit(topic: string, data: unknown) {
    if (attaching) {
      queueMicrotask(() => emit(topic, data));
      return;
    }
    for (const listener of topics.get(topic) ?? []) listener(data);
  }
  transport.attach(raw => {
    let message;
    try { message = JSON.parse(raw); } catch { return; }
    if (message?.jsonrpc !== '2.0') return;
    if (message.method === 'event') emit(message.params?.topic, message.params?.data);
    else if (message.method === 'event.gap') emit('event.gap', message.params);
    else pending.get(message.id)?.(message.error ? new Error(message.error.message) : undefined, message.result);
  }, rejectAll, () => emit('event.gap', {lost: 0, resync: true}));
  attaching = false;
  return {
    invoke<T = unknown>(method: string, params: unknown = {}): Promise<T> {
      return new Promise((resolve, reject) => {
        if (closed) return reject(new Error('client closed'));
        const id = ++nextRequestId;
        const timer = setTimeout(() => finish(new Error('request timed out')), timeout);
        function finish(error?: Error, data?: unknown) {
          clearTimeout(timer);
          pending.delete(id);
          if (error) reject(error);
          else resolve(data as T);
        }
        pending.set(id, finish);
        try { transport.send(JSON.stringify({jsonrpc:'2.0', id, method, params})); }
        catch (error) { finish(error instanceof Error ? error : new Error(String(error))); }
      });
    },
    on(topic: string, handler: (data: unknown) => void) {
      if (closed) throw new Error('client closed');
      const set = topics.get(topic) ?? new Set();
      topics.set(topic, set);
      set.add(handler);
      return () => { set.delete(handler); if (!set.size && topics.get(topic) === set) topics.delete(topic); };
    },
    close() {
      if (closed) return;
      closed = true;
      rejectAll('client closed');
      topics.clear();
      transport.detach();
    },
  };
}
