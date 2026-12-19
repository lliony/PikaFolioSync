import { defineConfig } from 'vite';

export default defineConfig({
  esbuild: { jsx: 'automatic', jsxImportSource: 'preact' },
  server: { host: '127.0.0.1', port: 1420, strictPort: true },
  build: { target: ['es2021', 'safari15'] },
});
