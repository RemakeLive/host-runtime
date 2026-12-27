import { expect, mock, test } from 'bun:test';
import { createWebSocketTransport } from '../client/websocket.ts';

const SOCKET_URL = 'ws://127.0.0.1';
const MIB = 1024 * 1024;

class Socket {
  readyState = 0;
  bufferedAmount = 0;
  onopen?: () => void;
  onmessage?: (event: { data: unknown }) => void;
  onclose?: () => void;
  sent: string[] = [];

  open() { this.readyState = 1; this.onopen?.(); }
  send(message: string) { this.sent.push(message); }
  receive(data: unknown) { this.onmessage?.({ data }); }
  close() { this.readyState = 3; this.onclose?.(); }
}

function fixture(options: Partial<Parameters<typeof createWebSocketTransport>[0]> = {}) {
  const sockets: Socket[] = [];
  let notifySocket: (socket: Socket) => void = () => {};
  const transport = createWebSocketTransport({
    url: SOCKET_URL,
    ...options,
    socket() {
      const socket = new Socket();
      sockets.push(socket);
      notifySocket(socket);
      return socket as unknown as WebSocket;
    },
  });
  return {
    transport,
    sockets,
    nextSocket() {
      return new Promise<Socket>(resolve => { notifySocket = resolve; });
    },
    async connect() {
      const opening = transport.connect();
      const socket = sockets.at(-1)!;
      socket.open();
      await opening;
      return socket;
    },
  };
}

test('guards sends, applies UTF-8 backpressure and delivers incoming text', async () => {
  const { transport, connect } = fixture();
  try {
    expect(() => transport.send('request')).toThrow('unavailable');
    const socket = await connect();
    const receive = mock();
    transport.attach(receive, mock(), mock());
    socket.bufferedAmount = MIB - 2;
    transport.send('é'); // Exactly two UTF-8 bytes.
    expect(() => transport.send('€')).toThrow('queue is full');
    expect(socket.sent).toEqual(['é']);
    socket.receive('response');
    expect(receive).toHaveBeenCalledWith('response');
  } finally {
    transport.detach();
  }
});

test('optional request limit extends only matching sends', async () => {
  const { transport, connect } = fixture({
    requestLimit: raw => raw === 'extended' ? MIB + 8 : MIB,
  });
  try {
    const socket = await connect();
    socket.bufferedAmount = MIB;
    transport.send('extended');
    expect(() => transport.send('regular')).toThrow('queue is full');
    socket.bufferedAmount++;
    expect(() => transport.send('extended')).toThrow('queue is full');
    expect(socket.sent).toEqual(['extended']);
  } finally {
    transport.detach();
  }
});

test('automatic reconnect rejects offline sends and never replays a mutation', async () => {
  const { transport, connect, nextSocket } = fixture();
  try {
    const before = await connect();
    const disconnected = mock(), reconnected = mock();
    transport.attach(mock(), disconnected, reconnected);
    transport.send('mutation');
    const replacement = nextSocket();
    before.close();
    expect(disconnected).toHaveBeenCalledTimes(1);
    expect(() => transport.send('offline')).toThrow('unavailable');
    const after = await replacement;
    after.open();
    expect(reconnected).toHaveBeenCalledTimes(1);
    expect(before.sent).toEqual(['mutation']);
    expect(after.sent).toEqual([]);
  } finally {
    transport.detach();
  }
});

for (const [kind, payload] of [
  ['binary', () => new Uint8Array([1])],
  ['oversized UTF-8 text', () => 'é'.repeat(4 * MIB + 1)],
] as const) {
  test(`closes on ${kind} instead of delivering it`, async () => {
    const { transport, connect } = fixture({ autoReconnect: false });
    try {
      const socket = await connect();
      const receive = mock(), disconnect = mock();
      transport.attach(receive, disconnect, mock());
      socket.receive(payload());
      expect(socket.readyState).toBe(3);
      expect(receive).not.toHaveBeenCalled();
      expect(disconnect).toHaveBeenCalledTimes(1);
    } finally {
      transport.detach();
    }
  });
}

test('bounds buffered startup bytes while preserving complete newer messages', async () => {
  const { transport, connect } = fixture();
  try {
    const socket = await connect();
    const body = 'x'.repeat(4 * MIB);
    socket.receive(`a${body}`);
    socket.receive(`b${body}`);
    const receive = mock(), gap = mock();
    transport.attach(receive, mock(), gap);
    expect(receive).toHaveBeenCalledTimes(1);
    expect(receive.mock.calls[0]?.[0]).toBe(`b${body}`);
    expect(gap).toHaveBeenCalledTimes(1);
  } finally {
    transport.detach();
  }
});

test('bounds buffered startup message count and reports a single gap', async () => {
  const { transport, connect } = fixture();
  try {
    const socket = await connect();
    for (let n = 0; n < 300; n++) socket.receive(String(n));
    const receive = mock(), gap = mock();
    transport.attach(receive, mock(), gap);
    expect(receive.mock.calls.map(([message]) => message))
      .toEqual(Array.from({ length: 256 }, (_, n) => String(n + 44)));
    expect(gap).toHaveBeenCalledTimes(1);
  } finally {
    transport.detach();
  }
});

test('detach settles an open attempt and ignores old socket callbacks', async () => {
  const status = mock();
  const { transport, sockets } = fixture({ status });
  const opening = transport.connect().catch(error => error);
  transport.detach();
  expect(await opening).toMatchObject({ message: expect.stringContaining('cancelled') });
  status.mockClear();
  sockets[0]?.open();
  sockets[0]?.receive('old');
  expect(status).not.toHaveBeenCalled();
  expect(() => transport.send('request')).toThrow('unavailable');
});

test('a new opening attempt cancels the old one and receives only current frames', async () => {
  const { transport, connect, sockets } = fixture();
  try {
    const old = transport.connect().catch(error => error);
    const current = await connect();
    expect(await old).toMatchObject({ message: expect.stringContaining('cancelled') });
    const receive = mock();
    transport.attach(receive, mock(), mock());
    sockets[0]?.open();
    sockets[0]?.receive('stale');
    current.receive('current');
    expect(receive.mock.calls).toEqual([['current']]);
  } finally {
    transport.detach();
  }
});

test('replacing an established connection invalidates old buffered state and pending work', async () => {
  const { transport, connect } = fixture();
  try {
    const before = await connect();
    before.receive('old buffered state');
    await connect();
    const receive = mock(), gap = mock(), disconnected = mock();
    transport.attach(receive, disconnected, gap);
    expect(receive).not.toHaveBeenCalled();
    expect(gap).toHaveBeenCalledTimes(1);
    await connect();
    expect(disconnected).toHaveBeenCalledWith(expect.stringContaining('connection replaced'));
  } finally {
    transport.detach();
  }
});

test('manual reconnect mode reports the loss without scheduling another socket', async () => {
  const sessionState = mock();
  const { transport, connect, sockets } = fixture({ autoReconnect: false, sessionState });
  try {
    const socket = await connect();
    socket.close();
    expect(sessionState.mock.calls).toEqual([['ok'], ['reconnecting']]);
    await Bun.sleep(600); // The first automatic retry would run after 500ms.
    expect(sockets).toHaveLength(1);
    await connect();
    expect(sockets).toHaveLength(2);
  } finally {
    transport.detach();
  }
});

test('attaching during an explicit session probe preserves the connection attempt', async () => {
  const probes: Array<(state: 'ok') => void> = [];
  const {transport, sockets} = fixture({session: {probe: () => new Promise(resolve => probes.push(resolve))}});
  try {
    const opening = transport.connect();
    transport.attach(mock(), mock(), mock());
    expect(probes).toHaveLength(1);
    probes[0]!('ok');
    await Bun.sleep(0);
    expect(sockets).toHaveLength(1);
    sockets[0]!.open();
    await opening;
  } finally {
    transport.detach();
  }
});

test('retries after a transient synchronous socket constructor failure', async () => {
  let attempts = 0;
  const retrySocket = new Socket();
  let created!: () => void;
  const retried = new Promise<void>(resolve => { created = resolve; });
  const transport = createWebSocketTransport({
    url: SOCKET_URL,
    socket() {
      if (++attempts === 1) throw new Error('temporary socket failure');
      created();
      return retrySocket as unknown as WebSocket;
    },
  });
  try {
    await expect(transport.connect()).rejects.toThrow('temporary socket failure');
    await retried;
    retrySocket.open();
    transport.send('recovered');
    expect(retrySocket.sent).toEqual(['recovered']);
  } finally {
    transport.detach();
  }
});

test('synchronous probe failure is an unavailable session and is retried', async () => {
  let attempts = 0;
  const transport = createWebSocketTransport({
    url: SOCKET_URL,
    session: {probe() {
      if (++attempts === 1) throw new Error('temporary probe failure');
      return Promise.resolve('expired');
    }},
  });
  try {
    await expect(transport.connect()).rejects.toThrow('unavailable');
    await Bun.sleep(650);
    expect(attempts).toBe(2);
  } finally {
    transport.detach();
  }
});
