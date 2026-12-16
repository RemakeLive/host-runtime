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
