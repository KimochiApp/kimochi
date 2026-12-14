import { createReadStream } from 'node:fs'
import { stat } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

const here = (file: string): string => fileURLToPath(new URL(file, import.meta.url))

const MEDIA_TYPES: Record<string, string> = {
  '.webp': 'image/webp',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.mp4': 'video/mp4',
  '.webm': 'video/webm',
  '.md': 'text/markdown; charset=utf-8'
}

/**
 * Development only: serves site-docs/public/whats-new/ at /__whats-new/, so What's new shows this
 * checkout's pictures and videos before they are deployed (frontend/bridge/whatsNew.ts). A built
 * app loads them from docs.kimochiapp.com instead. Ranges are honoured, as WebKit asks for video.
 */
function whatsNewMedia(): Plugin {
  const folder = here('site-docs/public/whats-new')
  return {
    name: 'kimochi-whats-new-media',
    configureServer(server) {
      server.middlewares.use('/__whats-new/', (req, res, next) => {
        const file = path.join(folder, decodeURIComponent((req.url ?? '').split('?')[0]))
        if (!file.startsWith(folder + path.sep)) return next()
        stat(file)
          .then((info) => {
            if (!info.isFile()) return next()
            res.setHeader('Content-Type', MEDIA_TYPES[path.extname(file)] ?? 'application/octet-stream')
            res.setHeader('Accept-Ranges', 'bytes')
            res.setHeader('Cache-Control', 'no-cache')
            const range = /^bytes=(\d*)-(\d*)$/.exec(req.headers.range ?? '')
            if (range) {
              const start = range[1] ? Number(range[1]) : 0
              const end = range[2] ? Math.min(Number(range[2]), info.size - 1) : info.size - 1
              res.statusCode = 206
              res.setHeader('Content-Range', `bytes ${start}-${end}/${info.size}`)
              res.setHeader('Content-Length', String(end - start + 1))
              createReadStream(file, { start, end }).pipe(res)
            } else {
              res.setHeader('Content-Length', String(info.size))
              createReadStream(file).pipe(res)
            }
          })
          .catch(() => next())
      })
    }
  }
}

// The Tauri window origin is `dist/`, which `scripts/prepare.mjs` builds as a byte-identical copy
// of the repository's `yomitan/` extension plus `host/` and `ui/`. The React bundle therefore emits
// into `dist/app/`, a path that does not exist in `yomitan/` (which has welcome.html and search.html
// at its root, so panel entries may not live at the root). `npm run verify` must keep passing.
export default defineConfig({
  root: here('frontend'),
  base: './',
  resolve: {
    alias: {
      // Plain-ESM modules owned by the overlay agent, shared rather than duplicated.
      '@ui': here('ui'),
      '@texthooker': here('frontend/texthooker'),
      '@kit': here('frontend/kit')
    }
  },
  build: {
    outDir: here('dist/app'),
    emptyOutDir: true,
    target: 'safari17',
    sourcemap: process.env.KIMOCHI_SOURCEMAPS === '1',
    rollupOptions: {
      input: {
        panel: here('frontend/panel.html'),
        'reader-popup': here('frontend/reader-popup.html'),
        welcome: here('frontend/welcome.html')
      }
    }
  },
  plugins: [react(), tailwindcss(), whatsNewMedia()]
})
