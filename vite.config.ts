import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // Keeps Rust compiler errors visible in the same terminal.
  clearScreen: false,
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  server: {
    port: 5173,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**', '**/crates/**', '**/target/**'] },
  },
  build: {
    // WebView2 updates itself, so there are no old browsers to support.
    target: 'chrome120',
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
});
