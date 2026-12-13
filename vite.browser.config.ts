import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

const here = (path: string): string => fileURLToPath(new URL(path, import.meta.url))

export default defineConfig({
  root: here('./frontend/browser-popup'),
  base: './',
  resolve: {
    alias: [
      { find: '@tauri-apps/api/core', replacement: here('./frontend/browser-popup/bridge.ts') },
      { find: '@ui', replacement: here('./ui') },
      { find: '@texthooker', replacement: here('./frontend/texthooker') },
      { find: '@kit', replacement: here('./frontend/kit') }
    ]
  },
  build: {
    outDir: here('./browser-extension/extension/popup'),
    emptyOutDir: true,
    rollupOptions: {
      preserveEntrySignatures: 'strict',
      input: {
        index: here('./frontend/browser-popup/index.html'),
        scanner: here('./frontend/browser-popup/scanner.ts')
      },
      output: { entryFileNames: '[name].js' }
    },
    target: 'chrome116',
    // Chrome's extension page CSP requires scripts to be files.
    modulePreload: { polyfill: false }
  },
  plugins: [react()]
})
