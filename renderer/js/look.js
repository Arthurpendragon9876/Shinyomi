// Shared window look for the Shinkai and Yomi packs: a blurred copy of the current banner behind the page (Shinkai).
// Runs in every window type, so browser windows and the Electron window look the same.
const backdrop = document.createElement('div')
backdrop.id = 'look-backdrop'
document.body.prepend(backdrop)

let shown = ''
const tick = () => {
  const banner = document.querySelector('.d-hero .bgimg')?.style.backgroundImage.match(/^url\("(.*)"\)$/)?.[1]
  const art = banner || document.querySelector('.hero .pn.on img, .hero .bg img.on, .hero .bg img')?.src
  if (art && art !== shown) { shown = art; backdrop.style.backgroundImage = `url(${JSON.stringify(art)})` }
}
setInterval(tick, 500)

// settings pages stay plain
const plain = () => document.documentElement.classList.toggle('look-plain', location.hash.startsWith('#/settings'))
addEventListener('hashchange', plain)
plain()

// ---- Adaptive colours: an opened title lends the page its banner colour; the Electron window also follows the desktop accent. ----
const shell = window.shinyomiShell
const tint = document.createElement('style')
document.head.append(tint)
// Electron reads the image in its main process; browser windows try the canvas and give up quietly if the image is not readable.
const colorOf = (src) => {
  if (shell?.color) return shell.color(src)
  return new Promise((done) => {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onerror = () => done(null)
    img.onload = () => {
      try {
        const c = document.createElement('canvas'), w = (c.width = 48), h = (c.height = 48)
        const x = c.getContext('2d'); x.drawImage(img, 0, 0, w, h)
        const d = x.getImageData(0, 0, w, h).data, bins = Array.from({ length: 24 }, () => ({ w: 0, h: 0, s: 0 }))
        for (let i = 0; i < d.length; i += 4) {
          const r = d[i], g = d[i + 1], b = d[i + 2], max = Math.max(r, g, b), df = max - Math.min(r, g, b)
          if (max < 40 || df < 25) continue
          const hue = 60 * (max === r ? ((g - b) / df + 6) % 6 : max === g ? (b - r) / df + 2 : (r - g) / df + 4)
          const wt = (df / max) * (df / 255), bin = bins[Math.floor(hue / 15) % 24]
          bin.w += wt; bin.h += hue * wt; bin.s += (df / max) * wt
        }
        const best = bins.reduce((a, b) => (b.w > a.w ? b : a))
        done(best.w ? [Math.round(best.h / best.w), Math.round(100 * best.s / best.w)] : null)
      } catch { done(null) }
    }
    img.src = src
  })
}

;(() => {
// Colours: an opened item lends the page its cover's colour; everywhere else the desktop's accent is used.
let system = null, item = null, cover = '', applied = ''
const palette = ([h, sat], dark) => {
  const s = Math.min(Math.max(sat, 35), 80)
  const c = (sv, l) => `hsl(${h} ${sv}% ${l}%) !important`
  return `--md-primary:${c(s, dark ? 78 : 38)};--md-on-primary:${c(s, dark ? 14 : 100)};--md-primary-container:${c(s * 0.7, dark ? 28 : 88)};--md-on-primary-container:${c(s, dark ? 90 : 18)};--md-secondary-container:${c(s * 0.4, dark ? 26 : 88)};--md-on-secondary-container:${c(s * 0.4, dark ? 90 : 18)};--md-primary-rgb:${rgb(h, s, dark ? 78 : 38)} !important;`
}
const rgb = (h, s, l) => {
  const a = (s / 100) * Math.min(l / 100, 1 - l / 100)
  return [0, 8, 4].map((n) => { const k = (n + h / 30) % 12; return Math.round(255 * (l / 100 - a * Math.max(-1, Math.min(k - 3, 9 - k, 1)))) }).join(' ')
}
// "Adaptive" is one more card in Settings > Appearance > Theme; picking any other theme turns it off.
const adaptive = () => localStorage.getItem('look.adaptive') !== '0'
const card = () => {
  const grid = document.querySelector('.theme-grid')
  if (!grid) return
  let own = grid.querySelector('#look-adaptive')
  if (!own) {
    own = document.createElement('button')
    own.id = 'look-adaptive'
    own.className = 'tcard'
    own.title = 'Follow the banner of the open title (and the desktop accent in the Electron window)'
    own.innerHTML = '<span class="tpv" style="background:#202024"><i style="background:conic-gradient(#ff8a80,#ffd180,#b9f6ca,#80d8ff,#b388ff,#ff8a80)"></i><em style="background:linear-gradient(90deg,#80d8ff,#b388ff)"></em></span><b>Adaptive</b>'
    own.onclick = () => { localStorage.setItem('look.adaptive', '1'); card(); paint() }
    grid.prepend(own)
  }
  own.classList.toggle('on', adaptive())
  if (adaptive()) grid.querySelectorAll('.tcard.on:not(#look-adaptive)').forEach((c) => c.classList.remove('on'))
}
document.addEventListener('click', (e) => {
  if (e.target.closest?.('.theme-grid .tcard:not(#look-adaptive)')) { localStorage.setItem('look.adaptive', '0'); paint() }
}, true)
new MutationObserver(card).observe(document.body, { childList: true, subtree: true })
const paint = () => {
  const colour = adaptive() ? item || system : null, dark = document.documentElement.dataset.mode !== 'light'
  const css = colour ? `html:root{${palette(colour, dark)}} html:root :is(.on-media,.hero,.d-hero,.cw-hero,.reader,.lightbox,.fan,.p-idle){${palette(colour, true)}}` : ''
  if (css !== applied) tint.textContent = applied = css
};
;(shell ? shell.accent() : Promise.resolve(null)).then((c) => { system = c; paint() })
addEventListener('focus', () => shell && shell.accent().then((c) => { system = c; paint() }))
setInterval(async () => {
  // an opened item takes both its colour and its wash from the banner
  const banner = document.querySelector('.d-hero .bgimg')?.style.backgroundImage.match(/^url\("(.*)"\)$/)?.[1]
  const src = banner ? new URL(banner, location.href).href : ''
  if (src !== cover) {
    cover = src
    item = null
    if (src) { const c = await colorOf(src); if (src === cover) item = c }
  }
  paint()
}, 500)

})()
