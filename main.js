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

// Remembers where the window was, so it comes back the same way: size, position and whether it was maximised.
const stateFile = () => path.join(app.getPath('userData'), 'window-state.json')

function loadState() {
  try {
    const s = JSON.parse(fs.readFileSync(stateFile(), 'utf8'))
    const num = (v) => Number.isFinite(v)
    if (!num(s.width) || !num(s.height) || s.width < 200 || s.height < 200) return null
    return { width: Math.round(s.width), height: Math.round(s.height), x: num(s.x) ? Math.round(s.x) : undefined, y: num(s.y) ? Math.round(s.y) : undefined, maximized: s.maximized === true }
  } catch { return null }
}

// a saved position only counts if enough of the window is still on a connected screen (a monitor may have been unplugged)
function onScreen(s) {
  if (s.x === undefined || s.y === undefined) return false
  return screen.getAllDisplays().some(({ workArea: a }) => {
    const w = Math.min(s.x + s.width, a.x + a.width) - Math.max(s.x, a.x)
    const h = Math.min(s.y + s.height, a.y + a.height) - Math.max(s.y, a.y)
    return w >= 120 && h >= 60
  })
}

function keepState(win, saved) {
  let last = saved || {}
  const save = () => {
    if (win.isDestroyed()) return
    // full screen (e.g. fullscreen video) and minimised windows report odd bounds, so keep what was saved before
    if (!win.isFullScreen() && !win.isMinimized()) last = { ...win.getNormalBounds(), maximized: win.isMaximized() }
    try { fs.mkdirSync(path.dirname(stateFile()), { recursive: true }); fs.writeFileSync(stateFile(), JSON.stringify(last)) } catch {}
  }
  let timer = null
  const soon = () => { clearTimeout(timer); timer = setTimeout(save, 500) }
  for (const e of ['resize', 'move', 'maximize', 'unmaximize']) win.on(e, soon)
  win.on('close', () => { clearTimeout(timer); save() })
}

async function open() {
  // `shinyomi open --electron` has already started the server and says where it is
  const given = process.env.SHINYOMI_URL
  const p = port(), origin = given ? new URL(given).origin : `http://127.0.0.1:${p}`
  if (!given) await ensureServer(p)
  const saved = loadState()
  const place = saved ? (onScreen(saved) ? { x: saved.x, y: saved.y } : { center: true }) : { center: true }
  const win = new BrowserWindow({
    width: saved ? saved.width : 1280, height: saved ? saved.height : 800, ...place, minWidth: 800, minHeight: 540,
    frame: systemFrame(), show: false,
    // Windows gets a plain opaque (square) window, which keeps Snap and edge resizing; elsewhere it is transparent for the rounded corners
    transparent: !systemFrame() && process.platform !== 'win32', backgroundColor: process.platform === 'win32' ? '#101014' : '#00000000', autoHideMenuBar: true, icon: [path.join(__dirname, 'icon.png'), path.join(root, 'renderer', 'assets', 'icon.png')].find((p) => fs.existsSync(p)),
    webPreferences: { additionalArguments: systemFrame() ? ['--system-frame'] : [], preload: path.join(__dirname, 'preload.js'), contextIsolation: true, sandbox: true },
  })
  const sync = () => win.webContents.send('max', win.isMaximized() || win.isFullScreen())
  // the size above is what "restore" goes back to
  if (saved?.maximized) win.maximize()
  win.show()
  keepState(win, saved)
  for (const e of ['maximize', 'unmaximize', 'enter-full-screen', 'leave-full-screen', 'enter-html-full-screen', 'leave-html-full-screen']) win.on(e, () => setTimeout(sync, 50))
  win.webContents.on('did-finish-load', sync)
  // links to other sites open in the normal browser
  const external = (url) => { if (/^https?:/.test(url)) shell.openExternal(url) }
  win.webContents.setWindowOpenHandler(({ url }) => { external(url); return { action: 'deny' } })
  win.webContents.on('will-navigate', (e, url) => { if (new URL(url).origin !== origin) { e.preventDefault(); external(url) } })
  await win.loadURL(origin + '/')
}

ipcMain.on('win', (e, what) => {
  const win = BrowserWindow.fromWebContents(e.sender)
  if (!win) return
  if (what === 'min') win.minimize()
  if (what === 'max') win.isMaximized() ? win.unmaximize() : win.maximize()
  if (what === 'close') win.close()
})

if (!app.requestSingleInstanceLock()) app.quit()
else {
  app.on('second-instance', () => { const w = BrowserWindow.getAllWindows()[0]; if (w) { w.restore(); w.focus() } })
  app.whenReady().then(open).catch((err) => { dialog.showErrorBox('ShinYomi', err.message); app.quit() })
  app.on('window-all-closed', () => app.quit())
  app.on('quit', () => server?.kill())
}
