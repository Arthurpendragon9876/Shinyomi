// ShinYomi desktop window: starts the Rust server if needed and shows it in a frameless Chromium window.
const { app, BrowserWindow, ipcMain, shell, dialog, nativeImage, systemPreferences, screen } = require('electron')
const { spawn, execFile } = require('child_process')
const path = require('path'), fs = require('fs'), os = require('os'), http = require('http')

// The installer writes "system" or "none" (default) to the file `titlebar` beside this one.
const systemFrame = () => { try { return fs.readFileSync(path.join(__dirname, 'titlebar'), 'utf8').trim() === 'system' } catch { return false } }

// System title bar: under XWayland a compositor without server-side decorations (Hyprland, sway, niri...) draws nothing.
// As a native Wayland client Chromium draws its own title bar there, so ask for that before the app starts.
if (systemFrame() && process.platform === 'linux' && process.env.WAYLAND_DISPLAY) app.commandLine.appendSwitch('ozone-platform', 'wayland')

app.setName('shinyomi')
app.setPath('userData', path.join(app.getPath('appData'), 'ShinYomi-shell'))

const root = path.join(__dirname, '..')
const bin = path.join(root, 'target', 'release', process.platform === 'win32' ? 'shinyomi.exe' : 'shinyomi')
let server = null

function port() {
  const base = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config')
  const dirs = process.env.SHINYOMI_DATA ? [process.env.SHINYOMI_DATA] : ['ShinYomi', 'Shinkai', 'DeepSync'].map((n) => path.join(base, n))
  const dir = dirs.find((d) => fs.existsSync(path.join(d, 'settings.json'))) || dirs[0]
  try { return JSON.parse(fs.readFileSync(path.join(dir, 'server.json'), 'utf8')).port || 7802 } catch { return 7802 }
}

const healthy = (p) => new Promise((done) => {
  const req = http.get(`http://127.0.0.1:${p}/__health`, { timeout: 800 }, (r) => { r.resume(); done(r.statusCode === 200) })
  req.on('error', () => done(false))
  req.on('timeout', () => req.destroy())
})

async function ensureServer(p) {
  if (await healthy(p)) return
  if (!fs.existsSync(bin)) throw new Error(`Server not built: ${bin}`)
  const env = { ...process.env, SHINYOMI_RENDERER: path.join(root, 'renderer'), SHINYOMI_EXTJS: path.join(root, 'extjs') }
  server = spawn(bin, ['serve'], { env, stdio: 'inherit' })
  for (let i = 0; i < 80; i++) {
    if (await healthy(p)) return
    await new Promise((r) => setTimeout(r, 250))
  }
  throw new Error('The ShinYomi server did not start')
}

// hue and saturation of the most prominent colour in a list of [r, g, b]
function dominant(pixels) {
  const bins = Array.from({ length: 24 }, () => ({ w: 0, h: 0, s: 0 }))
  for (const [r, g, b] of pixels) {
    const max = Math.max(r, g, b), d = max - Math.min(r, g, b)
    if (max < 40 || d < 25) continue // near black or grey says nothing about the colour
    const h = 60 * (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4)
    const w = (d / max) * (d / 255), bin = bins[Math.floor(h / 15) % 24]
    bin.w += w; bin.h += h * w; bin.s += (d / max) * w
  }
  const best = bins.reduce((a, b) => (b.w > a.w ? b : a))
  return best.w ? [Math.round(best.h / best.w), Math.round(100 * best.s / best.w)] : null
}

// The desktop's accent colour: the freedesktop portal on Linux (GNOME, KDE and others), Electron's own call elsewhere.
function accent() {
  return new Promise((done) => {
    if (process.platform !== 'linux') {
      const hex = systemPreferences.getAccentColor?.()
      return done(typeof hex === 'string' ? dominant([[0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16))]) : null)
    }
    execFile('gdbus', ['call', '--session', '--dest', 'org.freedesktop.portal.Desktop', '--object-path', '/org/freedesktop/portal/desktop',
      '--method', 'org.freedesktop.portal.Settings.Read', 'org.freedesktop.appearance', 'accent-color'], { timeout: 2000 }, (err, out) => {
      const n = String(out || '').match(/\d+\.?\d*(e-?\d+)?/g)
      done(!err && n && n.length >= 3 ? dominant([n.slice(-3).map((v) => Number(v) * 255)]) : null)
    })
  })
}

ipcMain.handle('accent', accent)
ipcMain.handle('color', async (e, url) => {
  try {
    if (!/^https?:/.test(url)) return null
    const img = nativeImage.createFromBuffer(Buffer.from(await (await e.sender.session.fetch(url)).arrayBuffer()))
    if (img.isEmpty()) return null
    const px = img.resize({ width: 32, height: 32 }).toBitmap(), list = []
    for (let i = 0; i < px.length; i += 4) list.push([px[i + 2], px[i + 1], px[i]])
    return dominant(list)
  } catch { return null }
})

// Windows: smooth rounded corners need a transparent window, and Windows can't resize or maximise those itself,
// so this does both by moving the window's bounds.
const ownFrame = () => process.platform === 'win32' && !systemFrame()
const windows = new WeakMap() // window -> { restore, full, drag }
const stateOf = (win) => windows.get(win) || windows.set(win, {}).get(win)
const isMax = (win) => (ownFrame() ? !!stateOf(win).restore : win.isMaximized()) || win.isFullScreen()
const tellMax = (win) => win.webContents.send('max', isMax(win) || !!stateOf(win).full)

function toggleMax(win) {
  if (!ownFrame()) return win.isMaximized() ? win.unmaximize() : win.maximize()
  const st = stateOf(win)
  if (st.full) return
  if (st.restore) {
    win.setBounds(st.restore)
    st.restore = null
  } else {
    st.restore = win.getBounds()
    win.setBounds(screen.getDisplayMatching(st.restore).workArea)
  }
  tellMax(win)
}

// video full screen: cover the whole display, taskbar included
function fullScreen(win, on) {
  const st = stateOf(win)
  if (on && !st.full) {
    st.full = win.getBounds()
    win.setBounds(screen.getDisplayMatching(st.full).bounds)
  } else if (!on && st.full) {
    win.setBounds(st.full)
    st.full = null
  }
  tellMax(win)
}

function stopResize(win) {
  clearInterval(stateOf(win).drag)
}

// follows the mouse while an edge or corner is held; `edge` is some of n, s, e, w
function startResize(win, edge) {
  stopResize(win)
  const from = screen.getCursorScreenPoint(), b = win.getBounds(), [minW, minH] = win.getMinimumSize()
  stateOf(win).drag = setInterval(() => {
    if (win.isDestroyed()) return
    const at = screen.getCursorScreenPoint(), dx = at.x - from.x, dy = at.y - from.y, next = { ...b }
    if (edge.includes('e')) next.width = Math.max(minW, b.width + dx)
    if (edge.includes('s')) next.height = Math.max(minH, b.height + dy)
    if (edge.includes('w')) { next.width = Math.max(minW, b.width - dx); next.x = b.x + b.width - next.width }
    if (edge.includes('n')) { next.height = Math.max(minH, b.height - dy); next.y = b.y + b.height - next.height }
    win.setBounds(next)
  }, 16)
}

async function open() {
  // `shinyomi open --electron` has already started the server and says where it is
  const given = process.env.SHINYOMI_URL
  const p = port(), origin = given ? new URL(given).origin : `http://127.0.0.1:${p}`
  if (!given) await ensureServer(p)
  const win = new BrowserWindow({
    width: 1280, height: 800, minWidth: 800, minHeight: 540, center: true,
    frame: systemFrame(), transparent: !systemFrame(), resizable: !ownFrame(), maximizable: !ownFrame(), autoHideMenuBar: true, icon: [path.join(__dirname, 'icon.png'), path.join(root, 'renderer', 'assets', 'icon.png')].find((p) => fs.existsSync(p)),
    webPreferences: { additionalArguments: systemFrame() ? ['--system-frame'] : ownFrame() ? ['--own-frame'] : [], preload: path.join(__dirname, 'preload.js'), contextIsolation: true, sandbox: true },
  })
  const sync = () => tellMax(win)
  for (const e of ['maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen', 'enter-html-full-screen', 'leave-html-full-screen']) win.on(e, () => setTimeout(sync, 50))
  win.webContents.on('did-finish-load', sync)
  if (ownFrame()) {
    win.on('enter-html-full-screen', () => fullScreen(win, true))
    win.on('leave-html-full-screen', () => fullScreen(win, false))
    win.on('blur', () => stopResize(win))
    win.on('closed', () => clearInterval(windows.get(win)?.drag))
  }
  // links to other sites open in the normal browser
  const external = (url) => { if (/^https?:/.test(url)) shell.openExternal(url) }
  win.webContents.setWindowOpenHandler(({ url }) => { external(url); return { action: 'deny' } })
  win.webContents.on('will-navigate', (e, url) => { if (new URL(url).origin !== origin) { e.preventDefault(); external(url) } })
  await win.loadURL(origin + '/')
}

ipcMain.on('resize', (e, edge) => {
  const win = BrowserWindow.fromWebContents(e.sender)
  if (!win || !ownFrame()) return
  if (/^[nsew]{1,2}$/.test(edge) && !isMax(win) && !stateOf(win).full) startResize(win, edge)
  else stopResize(win)
})

ipcMain.on('win', (e, what) => {
  const win = BrowserWindow.fromWebContents(e.sender)
  if (!win) return
  if (what === 'min') win.minimize()
  if (what === 'max') toggleMax(win)
  if (what === 'close') win.close()
})

if (!app.requestSingleInstanceLock()) app.quit()
else {
  app.on('second-instance', () => { const w = BrowserWindow.getAllWindows()[0]; if (w) { w.restore(); w.focus() } })
  app.whenReady().then(open).catch((err) => { dialog.showErrorBox('ShinYomi', err.message); app.quit() })
  app.on('window-all-closed', () => app.quit())
  app.on('quit', () => server?.kill())
}
