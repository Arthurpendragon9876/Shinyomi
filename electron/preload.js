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
    body { height: 100vh; overflow: hidden }
    #shell-drag { position: relative; flex: none; width: 100%; height: 34px; display: flex; align-items: center; justify-content: center; background: var(--bg, #202335); color: var(--text, #f1f1fb); border-bottom: 1px solid var(--line, #373b52); font: 600 13px system-ui, sans-serif; -webkit-app-region: drag }
    #shell-ctl { position: absolute; top: 0; right: 0; height: 34px; display: flex; -webkit-app-region: no-drag }
    #shell-ctl button { width: 46px; height: 34px; display: grid; place-items: center; border: 0; padding: 0; background: none; color: inherit; filter: none }
    #shell-ctl button:hover { background: rgb(128 128 128 / .22) }
    #shell-ctl button.close:hover { background: #e81123 }
    #shell-ctl svg { fill: none; stroke: currentColor; stroke-width: 1 }
    #shell-ctl svg { width: 12px; height: 12px }
    #shell-ctl button.close:hover { color: #fff }`
  const drag = document.createElement('div')
  drag.id = 'shell-drag'
  drag.textContent = 'ShinYomi'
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
  drag.append(ctl)
  document.head.append(style)
  document.getElementById('root').prepend(drag)
})
ipcRenderer.on('max', (_e, on) => document.documentElement.classList.toggle('shell-max', on))
