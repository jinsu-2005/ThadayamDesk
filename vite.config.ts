import path from 'node:path';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

const host = process.env.TAURI_DEV_HOST || '127.0.0.1';
const port = Number(process.env.VITE_PORT || 5173);

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: {
      '@': path.resolve(__dirname, 'src'),
      '@contracts': path.resolve(__dirname, 'shared/contracts'),
    },
  },
  server: {
    host,
    port,
    strictPort: true,
    hmr: {
      protocol: 'ws',
      host,
      port: port + 1000,
    },
    watch: {
      ignored: ['**/src-tauri/**', '**/.tools/**', '**/.worktrees/**', '**/.agent-skills/**'],
    },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_*'],
  build: {
    target: process.env.TAURI_ENV_PLATFORM === 'windows' ? 'chrome105' : 'safari13',
    minify: !process.env.TAURI_ENV_DEBUG ? 'esbuild' : false,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
});
