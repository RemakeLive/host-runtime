import {test, expect} from 'bun:test';
import {effectScope} from 'vue';
import {createWebViewTransport, createClient} from '../client/index.ts';
import {useHost} from '../client/vue.ts';

test('WebView matches replies and Vue disposal cancels pending requests', async () => {
  const target = {ipc:{postMessage(raw:string) {
    const {id,method} = JSON.parse(raw);
    if (method === 'echo') target.__webview_on_message__?.(JSON.stringify({jsonrpc:'2.0',id,result:42}));
  }}, __webview_on_message__: undefined as undefined | ((raw:string) => void)};
  const scope = effectScope();
  const client = scope.run(() => useHost(createWebViewTransport(target)))!;
  expect(await client.invoke('echo')).toBe(42);
  const pending = client.invoke('wait');
  scope.stop();
  await expect(pending).rejects.toThrow('closed');
  expect(target.__webview_on_message__).toBeUndefined();
});
test('a stale client cannot remove a newer bridge', () => {
  const target = {ipc:{postMessage() {}}};
  const old = createClient(createWebViewTransport(target));
  const current = createClient(createWebViewTransport(target));
  old.close();
  expect(Reflect.get(target,'__webview_on_message__')).toBeFunction();
  current.close();
});

test('a stale session probe cannot reopen a detached socket after reattachment', async () => {
  const {createWebSocketTransport} = await import('../client/index.ts');
  const probes: Array<(state:'expired'|'ok')=>void> = [];
  let opens = 0;
  const socket = createWebSocketTransport({
    url: 'ws://127.0.0.1',
    session: {probe: () => new Promise(resolve => probes.push(resolve))},
    socket() { opens++; throw new Error('unexpected connection'); },
  });
  const old = socket.connect();
  socket.detach();
  const next = socket.connect();
  probes[0]('ok');
  await expect(old).rejects.toThrow('cancelled');
  probes[1]('expired');
  await expect(next).rejects.toThrow('expired');
  expect(opens).toBe(0);
});

test('subscribers receive buffered startup events and gaps', async () => {
  const client = createClient({
    send() {},
    detach() {},
    attach(receive, _, gap) {
      receive(JSON.stringify({jsonrpc:'2.0',method:'event',params:{topic:'tick',data:42}}));
      gap();
    },
  });
  const seen: unknown[] = [];
  client.on('tick', data => seen.push(data));
  client.on('event.gap', data => seen.push(data));
  await Promise.resolve();
  expect(seen).toEqual([42,{lost:0,resync:true}]);
  client.close();
});

test('automatic retry survives a failed probe and stops on expiration', async () => {
  const {createWebSocketTransport} = await import('../client/index.ts');
  let attempts = 0;
  const socket = createWebSocketTransport({
    url:'ws://127.0.0.1',
    session: {probe: async () => {
      if (++attempts === 1) throw new Error('offline');
      return 'expired';
    }},
  });
  await expect(socket.connect()).rejects.toThrow('unavailable');
  await Bun.sleep(650);
  expect(attempts).toBe(2);
  socket.detach();
});

test('a delayed reply to a replaced WebView client cannot complete the new request', async () => {
  const requests: Array<{id: number}> = [];
  const target = {
    ipc: {postMessage(raw: string) { requests.push(JSON.parse(raw)); }},
    __webview_on_message__: undefined as undefined | ((raw: string) => void),
  };
  const old = createClient(createWebViewTransport(target));
  const earlier = old.invoke('old').catch(error => error);
  const current = createClient(createWebViewTransport(target));
  try {
    old.close();
    let resolved = false;
    const latest = current.invoke('current').then(value => { resolved = true; return value; });
    expect(requests[0]!.id).not.toEqual(requests[1]!.id);
    target.__webview_on_message__?.(JSON.stringify({jsonrpc: '2.0', id: requests[0]!.id, result: 'stale'}));
    await Promise.resolve();
    expect(resolved).toBe(false);
    target.__webview_on_message__?.(JSON.stringify({jsonrpc: '2.0', id: requests[1]!.id, result: 'current'}));
    expect(await latest).toBe('current');
    expect(await earlier).toMatchObject({ message: 'client closed' });
  } finally {
    old.close();
    current.close();
  }
});
