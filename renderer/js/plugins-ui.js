// Settings > Plugins: everything that changes how the whole app looks or behaves, split into sub-tabs:
// UI (look packs; colour themes live in Settings > Appearance), Fonts, Icons, Animation and System (install, server default, registry).
// Talks to the `themes:*` channels (crates/app/src/server.rs). A device's own choice is a cookie, so a phone and the server's own window can differ.
// Spacing lives in app.css (.pk-*), because h() sets inline styles through the CSSOM and unitless numbers are ignored there.
import { h, icon, api, toast, pack, S, saveSettings, switchEl } from './core.js'
import { setStartupAnimation } from './splash.js'
import { FONTS, ICON_SETS, chosenFont, chosenIconSet, applyFont } from './plugin-data.js'

const row = (title, desc, control) => h('div', { class: 's-row' }, h('div', null, h('b', null, title), desc && h('div', { class: 'd' }, desc)), control)
const setCookie = (id) => { document.cookie = `ds_pack=${encodeURIComponent(id)}; path=/; max-age=31536000; SameSite=Strict` }
const toB64 = (buf) => { let s = ''; const u = new Uint8Array(buf); for (let i = 0; i < u.length; i += 0x8000) s += String.fromCharCode(...u.subarray(i, i + 0x8000)); return btoa(s) }

const TABS = [['ui', 'UI'], ['fonts', 'Fonts'], ['icons', 'Icons'], ['animation', 'Animation'], ['system', 'System']]
let current = 'ui' // remembered while the page stays open

export function pluginsPane() {
  const box = h('div', { class: 'pk' })
  const tabs = h('div', { class: 'pk-tabs', role: 'tablist' })
  const body = h('div', { class: 'pk-body' })
  box.append(tabs, body)
  let data = null

  const run = async (fn, okMsg, reload) => {
    try { await fn(); if (okMsg) toast(okMsg); if (reload) location.reload(); else await load() } catch (e) { toast(e.message, true) }
  }
  const drawTabs = () => tabs.replaceChildren(...TABS.map(([k, name]) => h('button', { class: 'pk-tab' + (k === current ? ' on' : ''), role: 'tab', 'aria-selected': k === current, onclick: () => { current = k; drawTabs(); draw() } }, name)))

  // ---- UI -------------------------------------------------------------------------------------------------------
  const themeCard = (p, d) => {
    const on = p.id === pack.id
    return h('div', { class: 'card pk-card' + (on ? ' on' : '') },
      p.icon ? h('img', { class: 'pk-icon', src: p.icon, width: 52, height: 52, alt: '' }) : null,
      h('div', { class: 'pk-info' },
        h('div', { class: 'pk-name' }, h('b', null, p.name), h('span', { class: 'note' }, [p.version && 'v' + p.version, p.author, p.builtin ? 'built in' : 'community'].filter(Boolean).join(' · '))),
        p.description ? h('div', { class: 'note' }, p.description) : null,
        d.default === p.id ? h('div', { class: 'note' }, 'Server default: devices without their own choice get this one.') : null),
      h('div', { class: 'pk-actions' },
        on ? h('span', { class: 'pk-badge' }, 'In use') : h('button', { class: 'btn', onclick: () => { setCookie(p.id); location.reload() } }, 'Use on this device'),
        d.canManage && d.default !== p.id ? h('button', { class: 'btn', onclick: () => run(() => api('themes:setDefault', { id: p.id }), 'Server default changed') }, 'Make default') : null,
        d.canManage && !p.builtin ? h('button', { class: 'btn', title: 'Remove', onclick: () => confirm(`Remove ${p.name}?`) && run(async () => { await api('themes:uninstall', { id: p.id }); if (on) setCookie('') }, 'Removed', on) }, icon('trash', 18)) : null))
  }
  const uiTab = (d) => [
    h('p', { class: 'note pk-intro' }, 'A UI changes the whole look of the app: shapes, navigation, startup screen and name. Colour themes (Settings > Appearance), fonts and icons work with every UI.'),
    ...d.packs.map((p) => themeCard(p, d))]

  // ---- Fonts --------------------------------------------------------------------------------------------------------
  const fontsTab = () => {
    const on = chosenFont()
    const pick = (id) => { applyFont(id); draw() }
    const card = (id, name, sub, stack) => h('button', { class: 'card pk-pick' + (on === id ? ' on' : ''), onclick: () => pick(id), style: { fontFamily: stack } },
      h('span', { class: 'pk-pick-name' }, name), h('span', { class: 'pk-pick-sample' }, 'Aa  The quick brown fox 0123'), h('span', { class: 'note' }, sub))
    return [
      h('p', { class: 'note pk-intro' }, 'Pick the font for the whole app. It applies to this device and works with every UI. Built-in fonts cover Latin text; other scripts keep using your system font.'),
      card('', 'UI default', `Whatever the ${pack.name} UI uses`, 'var(--font)'),
      ...FONTS.map((f) => card(f.id, f.name, `${f.kind} · ${f.license}`, f.stack))]
  }

  // ---- Icons --------------------------------------------------------------------------------------------------------
  const PREVIEW = ['home', 'search', 'heart', 'clock', 'download', 'play', 'sliders', 'bookmark']
  const iconsTab = (d) => {
    const on = chosenIconSet()
    const act = d.packs.find((p) => p.id === pack.id)
    const own = Object.keys(act?.icons || {}).length
    const pick = (id) => { try { id ? localStorage.setItem('ds.iconset', id) : localStorage.removeItem('ds.iconset') } catch {} ; location.reload() }
    const strip = (name) => h('span', { class: 'pk-strip' }, ...PREVIEW.map((n) => h('span', { class: 'pk-strip-i' }, iconFrom(name, n))))
    const iconFrom = (setId, n) => setId ? h('span', { class: 'ico', style: { display: 'inline-block', width: '22px', height: '22px', background: 'currentColor', webkitMask: `url("plugins/icons/${setId}/${n}.svg") center / contain no-repeat`, mask: `url("plugins/icons/${setId}/${n}.svg") center / contain no-repeat` } }) : icon(n, 22)
    const card = (id, name, sub) => h('button', { class: 'card pk-pick' + (on === id ? ' on' : ''), onclick: () => on !== id && pick(id) },
      h('span', { class: 'pk-pick-name' }, name), strip(id), h('span', { class: 'note' }, sub))
    return [
      h('p', { class: 'note pk-intro' }, 'Pick the icon style for the whole app. Icons take the text colour, so every colour theme still works. The page reloads when you change it.'),
      card('', 'UI default', own ? `${pack.name} brings ${own} of its own icons` : `The standard ${pack.name} icons`),
      ...ICON_SETS.map((s) => card(s.id, s.name, `${s.license} · ${s.names.length} icons`))]
  }

  // ---- Animation ----------------------------------------------------------------------------------------------------
  const animationTab = () => {
    const D = document.documentElement.dataset
    return [
      h('p', { class: 'note pk-intro' }, 'The startup screen belongs to the theme. Turn it off here for every theme.'),
      row('Startup animation', `Play the ${pack.name} startup screen when the app opens`, switchEl(S.settings.startupAnimation !== false, async (v) => { await saveSettings({ startupAnimation: v }); setStartupAnimation(v) })),
      row('Minimum time on screen', 'From the active theme', h('span', { class: 'note' }, `${((+D.splashMin || 2700) / 1000).toFixed(1)} s`)),
      h('p', { class: 'note' }, 'Any key or click skips the startup screen.')]
  }

  // ---- System -------------------------------------------------------------------------------------------------------
  const systemTab = (d) => {
    const file = h('input', { type: 'file', accept: '.zip', class: 'hidden' })
    file.onchange = () => {
      const f = file.files[0]; file.value = ''
      if (!f) return
      if (f.size > 24 * 1024 * 1024) return toast('A plugin pack is at most 24 MB', true)
      run(async () => { const p = await api('themes:install', { data: toB64(await f.arrayBuffer()) }); toast(`Installed ${p.name}`) }, null, false)
    }
    const def = d.packs.find((p) => p.id === d.default)
    return [
      h('p', { class: 'note pk-intro' }, 'Install community packs and choose what devices get by default.'),
      d.canManage
        ? row('Install a community pack', 'A .zip with a manifest.json. Packs hold only styles, images, icons and fonts, never code, and cannot load anything from the internet.', h('div', null, file, h('button', { class: 'btn', onclick: () => file.click() }, icon('download', 18), 'Choose .zip')))
        : h('p', { class: 'note' }, 'Installing packs is done on the server machine (or enable “Allow admin actions from other devices” under Settings > Server).'),
      row('Server default theme', 'Devices that have not chosen their own theme get this one', h('span', { class: 'note' }, def ? def.name : d.default)),
      row('Community browser', 'Browse packs shared in the ShinYomi registry. Coming once the registry page is up.', h('span', { class: 'note' }, 'Soon'))]
  }

  const draw = () => {
    if (!data) return
    const f = { ui: uiTab, fonts: fontsTab, icons: iconsTab, animation: animationTab, system: systemTab }[current]
    body.replaceChildren(...f(data).filter(Boolean))
  }
  async function load() {
    try { data = await api('themes:list') } catch (e) { body.replaceChildren(h('p', { class: 'note' }, 'Plugins are not available: ' + e.message)); return }
    drawTabs(); draw()
  }
  drawTabs()
  load()
  return box
}
