import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// In development Vite forwards API calls to the backend: by default one
// started with `cargo run` on :8080, or another, e.g.
// QUESTR_API=http://127.0.0.1:8081 npm run dev   (a running container)
declare const process: { env: Record<string, string | undefined> };
const api = process.env.QUESTR_API ?? 'http://127.0.0.1:8080';

export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: { '/api': { target: api, ws: true } },
  },
});
