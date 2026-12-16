import { onScopeDispose } from 'vue';
import { createClient, type ControlTransport } from './index.js';

export function useHost(transport: ControlTransport, timeout?: number) {
  const client = createClient(transport, timeout);
  onScopeDispose(client.close);
  return client;
}

export function useHostEvent(client: Pick<ReturnType<typeof createClient>, 'on'>, topic: string, handler: (data: unknown) => void) {
  onScopeDispose(client.on(topic, handler));
}
