// Startup screen controller. The markup comes from the active theme pack (served inside index.html so it paints on the very first frame);
// this only decides when to hide it. Timings come from the pack's manifest (data-splash-min / -hold / -remove).
let el = document.getElementById('splash')
const t0 = performance.now()
const D = document.documentElement.dataset
const num = (v, d) => (Number.isFinite(+v) && +v >= 0 ? +v : d)
const MIN = num(D.splashMin, 2700), HOLD = num(D.splashHold, 0), REMOVE = num(D.splashRemove, 400)
let timer, gone = false
if (el && D.splash === 'off') { el.remove(); el = null }

// `quick`: the person pressed a key or clicked, so skip the closing flourish.
const finish = (quick) => {
  if (!el || gone) return
  gone = true
  clearTimeout(timer)
  try { sessionStorage.setItem('ds.splashDone', '1') } catch {}
  el.classList.add('done') // packs may animate this (the Yomi ring closes into a full circle)
  const gate = el
  setTimeout(() => gate.classList.add('out'), quick === true ? 0 : HOLD)
  setTimeout(() => gate.remove(), quick === true ? Math.min(450, REMOVE) : HOLD + REMOVE)
}
if (el) { addEventListener('keydown', () => finish(true), { once: true }); el.addEventListener('pointerdown', () => finish(true), { once: true }) }

// Called when the app is ready; keeps the animation on screen long enough to play.
export function dismissSplash(minMs = MIN) {
  if (!el || gone) return
  clearTimeout(timer)
  timer = setTimeout(finish, Math.max(0, minMs - (performance.now() - t0)))
}

// Remember the setting where theme-boot.js can read it before first paint.
export function setStartupAnimation(on) {
  try { localStorage.setItem('ds.splash', on === false ? '0' : '1') } catch {}
}
