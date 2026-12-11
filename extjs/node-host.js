'use strict'
// Runs ONE Mangayomi / LNReader source for the Rust build. The Rust app starts `node node-host.js` per source and talks to it
// with one JSON object per line on stdin / stdout. This file only adapts that transport to worker.js (the same worker the
// Electron build forks), so the extension engine itself is unchanged.
const readline = require('readline')
const out = process.stdout
process.send = (m) => { try { out.write(JSON.stringify(m) + '\n') } catch {} }
const rl = readline.createInterface({ input: process.stdin })
process.on('message', async (m) => {
  if (!m || m.type !== 'sanitize') return
  try {
    const { cleanNovelHtml } = require('./sanitize')
    const wrap = (u, h) => {
      let s = `${m.prefix}?u=${Buffer.from(u).toString('base64url')}`
      if (h && Object.keys(h).length) s += `&h=${Buffer.from(JSON.stringify(h)).toString('base64url')}`
      return s
    }
    process.send({ id: m.id, ok: true, result: cleanNovelHtml(m.html, { baseUrl: m.baseUrl, proxyUrl: wrap, headers: m.headers || {} }) })
  } catch (e) { process.send({ id: m.id, ok: false, error: { message: String((e && e.message) || e) } }) }
})
require('./worker.js') // registers its own 'message' handler and announces itself with { type: 'ready' }
rl.on('line', (line) => { try { process.emit('message', JSON.parse(line)) } catch {} })
rl.on('close', () => process.exit(0))
