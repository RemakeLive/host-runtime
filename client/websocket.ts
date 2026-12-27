import type { ControlTransport } from './transport.js';
const OWNER_RESPONSE_BYTES = 8 * 1024 * 1024;
const REQUEST_QUEUE_BYTES = 1024 * 1024;


export type LocalSessionState = 'ok' | 'expired' | 'unavailable';

/** A failed session probe, so callers never mistake auth loss for a blip. */
export class LocalSessionError extends Error {
  constructor(readonly kind: Exclude<LocalSessionState, 'ok'>) {
    super(kind === 'expired' ? 'Local browser session expired' : 'Local host unavailable');
    this.name = 'LocalSessionError';
  }
}

/** No queued/replayed requests: accepted mutations may finish after disconnect. */
export function createWebSocketTransport(options: {
  url: string;
  name?: string;
  requestLimit?: (message: string, bytes: number) => number;
  socket?: (url: string) => WebSocket;
  status?: (status: string) => void;
  /** When false, the owner retries; the transport only reports the loss. */
  autoReconnect?: boolean;
  /** Preflight that distinguishes an expired cookie from an unreachable host. */
  session?: { probe: () => Promise<LocalSessionState> };
  sessionState?: (state: LocalSessionState | 'reconnecting') => void;
}): ControlTransport & { connect(): Promise<void> } {
  const makeSocket = options.socket ?? ((url: string) => new WebSocket(url));
  let socket: WebSocket | undefined;
  let generation = 0;
  let stopped = false;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let failures = 0;
  let cancelOpening: (() => void) | undefined;
  let probing: number | undefined;
  let wasConnected = false;
  const initialMessages: string[] = [];
  let initialBytes = 0;
  let initialGap = false;
  let receive: ((raw: string) => void) | undefined;
  let disconnected: ((reason: string) => void) | undefined;
  let reconnected: (() => void) | undefined;

  function scheduleRetry(ticket: number) {
    if (options.autoReconnect === false || stopped || ticket !== generation || retry !== undefined) return;
    const delay = Math.min(30_000, 500 * 2 ** Math.min(failures++, 6));
    retry = setTimeout(() => {
      retry = undefined;
      if (!stopped && ticket === generation) void connect().catch(() => {});
    }, delay);
  }

  function connect(): Promise<void> {
    const ticket = ++generation;
    clearTimeout(retry); retry = undefined;
    const previous = socket; socket = undefined;
    if (previous?.readyState === 1) {
      initialMessages.length = 0; initialBytes = 0; initialGap = true;
      disconnected?.('connection replaced; accepted operations may still complete');
    }
    cancelOpening?.(); cancelOpening = undefined;
    previous?.close();
    stopped = false;
    options.status?.(wasConnected ? `Reconnecting to ${options.name ?? 'host'}…` : `Connecting to ${options.name ?? 'host'}…`);
    const open = (): Promise<void> => new Promise((resolve, reject) => {
      let current: WebSocket;
      try {
        current = makeSocket(options.url);
      } catch (error) {
        // The constructor can fail synchronously; there is no socket close
        // event to drive retries in that case.
        options.sessionState?.('unavailable');
        options.status?.('Local host unavailable.');
        scheduleRetry(ticket);
        reject(error);
        return;
      }
      socket = current;
      const deadline = setTimeout(() => current.close(), 10_000);
      cancelOpening = () => {
        clearTimeout(deadline);
        reject(new Error('Local browser connection cancelled'));
      };
      current.onopen = () => {
        if (socket !== current || stopped) return;
        clearTimeout(deadline);
        cancelOpening = undefined;
        failures = 0;
        options.sessionState?.('ok');
        options.status?.('Connected');
        if (wasConnected) reconnected?.();
        wasConnected = true;
        resolve();
      };
      current.onmessage = (event) => {
        if (socket !== current || stopped) return;
        if (typeof event.data !== 'string') { current.close(); return; }
        const size = new TextEncoder().encode(event.data).length;
        if (size > OWNER_RESPONSE_BYTES) { current.close(); return; }
        if (receive) receive(event.data);
        else {
          while (initialMessages.length >= 256 || initialBytes + size > OWNER_RESPONSE_BYTES) {
            const dropped = initialMessages.shift();
            if (dropped === undefined) break;
            initialBytes -= new TextEncoder().encode(dropped).length;
            initialGap = true;
          }
          initialMessages.push(event.data); initialBytes += size;
        }
      };
      current.onclose = () => {
        clearTimeout(deadline);
        if (socket !== current || stopped) return;
        socket = undefined;
        cancelOpening = undefined;
        initialMessages.length = 0; initialBytes = 0;
        if (wasConnected) initialGap = true;
        options.sessionState?.('reconnecting');
        options.status?.('Disconnected. Reconnecting…');
        disconnected?.('connection lost; accepted operations may still complete');
        reject(new Error('Local host unavailable or pairing expired'));
        scheduleRetry(ticket);
      };
      current.onerror = () => { if (socket === current && !stopped) current.close(); };
    });
    if (!options.session) return open();
    probing = ticket;
    let probe: Promise<LocalSessionState>;
    try {
      probe = options.session.probe();
    } catch {
      probe = Promise.resolve('unavailable');
    }
    return probe.catch(() => 'unavailable' as const).then((state) => {
      if (probing === ticket) probing = undefined;
      if (stopped || ticket !== generation) throw new Error('Local browser connection cancelled');
      if (state === 'ok') return open();
      options.sessionState?.(state);
      options.status?.(state === 'expired' ? 'Pairing expired. Pair again to continue.' : 'Local host unavailable.');
      if (state === 'unavailable') scheduleRetry(ticket);
      throw new LocalSessionError(state);
    });
  }
  return {
    connect,
    send(message) {
      if (socket?.readyState !== 1) throw new Error('local browser connection is unavailable');
      const bytes = new TextEncoder().encode(message).length;
      const limit = options.requestLimit?.(message, bytes) ?? REQUEST_QUEUE_BYTES;
      if (socket.bufferedAmount + bytes > limit) {
        throw new Error('local browser send queue is full');
      }
      socket.send(message);
    },
    attach(onMessage, onDisconnect, onReconnect) {
      receive = onMessage;
      disconnected = onDisconnect;
      reconnected = onReconnect;
      for (const message of initialMessages.splice(0)) onMessage(message);
      initialBytes = 0;
      if (initialGap) { initialGap = false; onReconnect(); }
      if (!socket && retry === undefined && probing === undefined) void connect().catch(() => {});
    },
    detach() {
      generation++;
      stopped = true;
      probing = undefined;
      clearTimeout(retry);
      retry = undefined;
      const previous = socket; socket = undefined;
      cancelOpening?.(); cancelOpening = undefined;
      previous?.close();
      initialMessages.length = 0; initialBytes = 0; initialGap = false;
      receive = undefined;
      disconnected = undefined;
      reconnected = undefined;
    },
  };
}
