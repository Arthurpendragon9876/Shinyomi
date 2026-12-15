// Draws the window buttons and drag strip on top of the ShinYomi UI. Same on every OS.
const { contextBridge, ipcRenderer } = require('electron')
contextBridge.exposeInMainWorld('shinyomiShell', {
  accent: () => ipcRenderer.invoke('accent'),
  color: (url) => ipcRenderer.invoke('color', url),
})

addEventListener('DOMContentLoaded', () => {
  if (process.argv.includes('--system-frame')) return // the desktop draws the frame and buttons
  const style = document.createElement('style')
  style.textContent = `
    #titlebar, #winctl, #windrag { display: none !important }
    /* rounded window: <body> is clipped, and <html> gets an invisible background so nothing paints outside that clip */
    html { background: linear-gradient(transparent, transparent) !important }
    html:not(.shell-max) body { clip-path: inset(0 round 12px) }
    .shell-max #shell-drag, .shell-max .shell-grip { display: none }
    .shell-grip { position: fixed; z-index: 2147483647; -webkit-app-region: no-drag }
    body { height: 100vh; overflow: hidden }
    #shell-drag { position: fixed; top: 0; left: 0; right: 150px; height: 24px; z-index: 2147483646; -webkit-app-region: drag }
    #shell-ctl { position: fixed; top: 0; right: 0; z-index: 2147483647; display: flex; -webkit-app-region: no-drag }
    #shell-ctl button { width: 46px; height: 32px; display: grid; place-items: center; border: 0; padding: 0; background: none; color: #fff; filter: drop-shadow(0 0 2px #000) }
    #shell-ctl button:hover { background: rgb(128 128 128 / .3) }
    #shell-ctl button.close:hover { background: #e81123 }
    #shell-ctl svg { fill: none; stroke: currentColor; stroke-width: 1 }
    /* soft blur of whatever is behind the buttons, fading out with no edge */
    #shell-blur { position: fixed; top: 0; right: 0; width: 260px; height: 84px; z-index: 2147483645; pointer-events: none; backdrop-filter: blur(16px); -webkit-mask-image: radial-gradient(farthest-side at top right, #000 45%, transparent) }
    .hero .tools { top: 44px !important }
    .pc-top { padding-right: 150px !important }`
  const drag = document.createElement('div')
  drag.id = 'shell-drag'
  const blur = document.createElement('div')
  blur.id = 'shell-blur'
  const ctl = document.createElement('div')
  ctl.id = 'shell-ctl'
  for (const [name, label, d] of [['min', 'Minimise', 'M1 6h10'], ['max', 'Maximise', 'M1.5 1.5h9v9h-9z'], ['close', 'Close', 'M1.5 1.5l9 9M10.5 1.5l-9 9']]) {
    const b = document.createElement('button')
    b.className = name
    b.title = label
    b.innerHTML = `<svg width="12" height="12" viewBox="0 0 12 12"><path d="${d}"/></svg>`
    b.onclick = () => ipcRenderer.send('win', name)
    ctl.append(b)
  }
  document.head.append(style)
  document.body.append(blur, drag, ctl)
  if (!process.argv.includes('--own-frame')) return
  // Windows: invisible strips along the edges and corners to resize by
  const T = '5px', C = '12px'
  for (const [edge, cursor, css] of [
    ['n', 'ns', { top: 0, left: C, right: C, height: T }], ['s', 'ns', { bottom: 0, left: C, right: C, height: T }],
    ['w', 'ew', { left: 0, top: C, bottom: C, width: T }], ['e', 'ew', { right: 0, top: C, bottom: C, width: T }],
    ['nw', 'nwse', { top: 0, left: 0, width: C, height: C }], ['se', 'nwse', { bottom: 0, right: 0, width: C, height: C }],
    ['ne', 'nesw', { top: 0, right: 0, width: T, height: T }], ['sw', 'nesw', { bottom: 0, left: 0, width: C, height: C }],
  ]) {
    const grip = document.createElement('div')
    grip.className = 'shell-grip'
    Object.assign(grip.style, css, { cursor: cursor + '-resize' })
    grip.onpointerdown = (e) => { if (e.button !== 0) return; grip.setPointerCapture(e.pointerId); ipcRenderer.send('resize', edge) }
    grip.onpointerup = grip.onlostpointercapture = () => ipcRenderer.send('resize', '')
    document.body.append(grip)
  }
})
ipcRenderer.on('max', (_e, on) => document.documentElement.classList.toggle('shell-max', on))
