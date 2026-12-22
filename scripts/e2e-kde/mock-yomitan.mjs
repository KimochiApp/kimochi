#!/usr/bin/env node
// A stand-in for the Yomitan API (Yomitan's local HTTP server) on 127.0.0.1:19633, so the
// Yomitan API pop-up has an entry to show without a browser or Yomitan. Every lookup returns the
// same recorded entry; /tokenize splits text into two-character words. /requests lists the texts asked
// for so far ([{url, text}]), for a test to see what was looked up.
//
//   node scripts/e2e-kde/mock-yomitan.mjs [fixture.json] [--port 19633]
//
// The fixture defaults to scripts/fixtures/dictionary-previews/yomitan-api.json. Point Kimochi at
// it with Settings → Dictionary → Yomitan API (default address), or
// `kimochi settings set yomitanSettings '{"customApiUrl":"","popupType":"custom-api"}'`.
import http from 'node:http'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = fileURLToPath(new URL('.', import.meta.url))
const argv = process.argv.slice(2)
const portAt = argv.indexOf('--port')
const port = portAt >= 0 ? Number(argv[portAt + 1]) : 19633
const file = argv.find((a, i) => !a.startsWith('--') && argv[i - 1] !== '--port')
const fixture = JSON.parse(readFileSync(file ?? join(here, '../fixtures/dictionary-previews/yomitan-api.json'), 'utf8'))

const tokens = (text) => {
  const content = []
  for (let i = 0; i < text.length; i += 2) {
    const t = text.slice(i, i + 2)
    const source = {
      originalText: t,
      transformedText: t,
      deinflectedText: t,
      matchType: 'exact',
      matchSource: 'term',
      isPrimary: true
    }
    content.push([{ text: t, reading: '', headwords: [[{ term: t, reading: t, sources: [source] }]] }])
  }
  return [{ id: 'scan', source: 'scanning-parser', dictionary: null, index: 0, content }]
}

const requests = []
http
  .createServer((req, res) => {
    let body = ''
    req.on('data', (chunk) => (body += chunk))
    req.on('end', () => {
      let json = {}
      try {
        json = JSON.parse(body || '{}')
      } catch {
        // Not JSON: answer as if the body were empty.
      }
      const send = (value, code = 200) => {
        res.writeHead(code, { 'content-type': 'application/json' })
        res.end(JSON.stringify(value))
      }
      if (req.url === '/requests') return send(requests)
      requests.push({ url: req.url, text: json.text ?? null })
      if (req.url === '/tokenize') return send(tokens(String(json.text ?? '')))
      if (req.url === '/ankiFields') return send({ fields: fixture.entries, audioMedia: [], dictionaryMedia: [] })
      if (req.url === '/version' || req.url === '/yomitanVersion') return send({ version: '26.11.25.0' })
      return send({ error: 'unsupported' }, 400)
    })
  })
  .listen(port, '127.0.0.1', () => console.log(`mock Yomitan API on 127.0.0.1:${port}`))
