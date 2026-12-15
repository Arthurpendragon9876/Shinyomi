// ShinYomi desktop window: starts the Rust server if needed and shows it in a frameless Chromium window.
const { app, BrowserWindow, ipcMain, shell, dialog, nativeImage, systemPreferences } = require('electron')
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

// a rounded rectangle as the list of rectangles setShape() takes: one strip per pixel row in the corners
function roundedRects(w, h, r) {
  const rects = [{ x: 0, y: r, width: w, height: h - 2 * r }]
  for (let y = 0; y < r; y++) {
    const inset = Math.round(r - Math.sqrt(r * r - (r - y - 0.5) ** 2))
    rects.push({ x: inset, y, width: w - 2 * inset, height: 1 }, { x: inset, y: h - 1 - y, width: w - 2 * inset, height: 1 })
  }
  return rects
}

async function open() {
  // `shinyomi open --electron` has already started the server and says where it is
  const given = process.env.SHINYOMI_URL
  const p = port(), origin = given ? new URL(given).origin : `http://127.0.0.1:${p}`
  if (!given) await ensureServer(p)
  const win = new BrowserWindow({
    width: 1280, height: 800, minWidth: 800, minHeight: 540, center: true,
    frame: systemFrame(), transparent: !systemFrame() && process.platform !== 'win32', backgroundColor: process.platform === 'win32' ? '#101014' : '#00000000', autoHideMenuBar: true, icon: [path.join(__dirname, 'icon.png'), path.join(root, 'renderer', 'assets', 'icon.png')].find((p) => fs.existsSync(p)),
    webPreferences: { additionalArguments: systemFrame() ? ['--system-frame'] : [], preload: path.join(__dirname, 'preload.js'), contextIsolation: true, sandbox: true },
  })
  // Windows: a resizable window can't be transparent, and the system doesn't round this frameless one, so cut the corners off the window itself.
  const round = () => {
    if (process.platform !== 'win32' || systemFrame()) return
    if (win.isMaximized() || win.isFullScreen()) return win.setShape([]) // an empty list restores the plain rectangle
    const [w, h] = win.getSize()
    win.setShape(roundedRects(w, h, 12))
  }
  const sync = () => { round(); win.webContents.send('max', win.isMaximized() || win.isFullScreen()) }
  win.on('resize', round)
  round()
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
