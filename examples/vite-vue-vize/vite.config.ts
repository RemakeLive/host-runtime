import { defineConfig } from 'vite';
import vize from '@vizejs/vite-plugin';

export default defineConfig({
  base: './',
  plugins: [vize()],
  server: { host: '127.0.0.1', port: 5173, strictPort: true },
});
