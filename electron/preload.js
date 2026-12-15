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
    ${process.platform === 'win32' ? '' : 'html:not(.shell-max) body { clip-path: inset(0 round 12px) }'}
    body { height: 100vh; overflow: hidden }
    #shell-drag { position: fixed; top: 0; left: 0; right: 150px; height: 24px; z-index: 2147483646; -webkit-app-region: drag }
    #shell-ctl { position: fixed; top: 0; right: 0; z-index: 2147483647; display: flex; -webkit-app-region: no-drag }
    #shell-ctl button { width: 46px; height: 32px; display: grid; place-items: center; border: 0; padding: 0; background: none; color: #fff; filter: drop-shadow(0 0 2px #000) }
    #shell-ctl button:hover { background: rgb(128 128 128 / .3) }
    #shell-ctl button.close:hover { background: #e81123 }
    #shell-ctl svg { fill: none; stroke: currentColor; stroke-width: 1 }
    /* soft blur of whatever is behind the buttons, fading out with no edge */
    #shell-blur { position: fixed; top: 0; right: 0; width: 260px; height: 84px; z-index: 2147483645; pointer-events: none; backdrop-filter: blur(16px); -webkit-mask-image: radial-gradient(farthest-side at top right, #000 45%, transparent) }
    /* the home toolbar sits on the left of the banner so it stays clear of the window buttons; 28px keeps it below the drag strip.
       Yomi runs its banner under the sidebar and moves the text over by the sidebar width, so the toolbar moves over the same way. */
    .hero:not(.card) .tools { top: 28px !important; right: auto !important; left: 32px !important }
    html:not([data-pack="shinkai"]) .hero:not(.card) .tools { left: calc(var(--pad) + var(--sidebar-w)) !important }
    /* the card banner has its poster on the left, so its toolbar stays on the right, just below the window buttons */
    .hero.card .tools { top: 44px !important }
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
})
ipcRenderer.on('max', (_e, on) => document.documentElement.classList.toggle('shell-max', on))
