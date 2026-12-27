<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref } from 'vue';
type HostWindow = Window & { ipc?: { postMessage(value: string): void }; __webview_on_message__?: (value: string) => void };
const host = window as HostWindow;
const status = ref('Waiting for the native host');
const text = ref('Hello from Vue');
let id = 0;
let timeout: ReturnType<typeof setTimeout> | undefined;
function inspect() { host.ipc?.postMessage('open-devtools'); }
function echo() {
  if (!host.ipc) { status.value = 'Open this page in the native Rust host'; return; }
  status.value = 'Waiting…';
  const requestId = ++id;
  clearTimeout(timeout);
  timeout = setTimeout(() => { if (id === requestId) status.value = 'Host did not respond'; }, 3000);
  host.ipc.postMessage(JSON.stringify({ jsonrpc: '2.0', id: requestId, method: 'echo', params: text.value }));
}
onMounted(() => {
  host.__webview_on_message__ = async (raw) => {
    try {
      const response = JSON.parse(raw);
      if (response.id !== id) return;
      clearTimeout(timeout);
      status.value = typeof response.result === 'string' ? response.result : 'Unexpected response';
      await nextTick();
      if (status.value === 'Hello from Vue' && document.querySelector('output')?.textContent?.trim() === status.value) host.ipc?.postMessage('vue-rendered');
    } catch { status.value = 'Invalid host response'; }
  };
  echo();
});
onUnmounted(() => { clearTimeout(timeout); delete host.__webview_on_message__; });
</script>
<template>
  <main>
    <h1>Native host</h1>
    <p>Vite + Vue + Vize</p>
    <form @submit.prevent="echo">
      <label for="message">Message</label>
      <input id="message" v-model="text" maxlength="256" />
      <button>Send to Rust</button>
    </form>
    <button type="button" @click="inspect">Open DevTools</button>
    <output aria-live="polite">{{ status }}</output>
  </main>
</template>
<style scoped>
:global(body) { margin: 0; font: 16px system-ui; color: #18222f; background: #f5f7fa; }
main { max-width: 28rem; margin: 2rem auto; padding: 1rem; }
form { display: grid; gap: .5rem; }
input, button { font: inherit; padding: .65rem; border: 1px solid #64748b; border-radius: .25rem; }
button { background: #134e4a; color: white; cursor: pointer; }
output { display: block; margin-top: 1rem; padding: .75rem; background: white; }
</style>
