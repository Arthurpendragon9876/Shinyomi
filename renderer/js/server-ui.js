// Settings > Server: network access, password, desktop app install, and remote ShinYomi servers.
// Talks to the `server:*` channels handled by the Rust server itself (crates/app/src/server.rs).
import { h, icon, api, toast, switchEl } from './core.js'

const row = (title, desc, control) => h('div', { class: 's-row' }, h('div', null, h('b', null, title), desc && h('div', { class: 'd' }, desc)), control)
const sw = (on, fn) => switchEl(!!on, fn)
const text = (value, ph, fn, w = 220) => { const el = h('input', { class: 'input', style: { width: w }, placeholder: ph || '', value: value || '' }); el.onchange = () => fn(el.value); return el }

export function serverPane() {
  const box = h('div')
  const load = async () => {
    let d
    try { d = await api('server:get') } catch (e) { box.replaceChildren(h('p', { class: 'note' }, 'Server settings are not available: ' + e.message)); return }
    const { config: c, status: st } = d
    const can = st.you.admin, local = st.you.local, inst = st.installed
    const run = async (fn, ok) => { try { const r = await fn(); if (ok) toast(typeof ok === 'function' ? ok(r) : ok); } catch (e) { toast(e.message, true) } if (!box.dataset.gone) load() }
    const set = (patch, ok) => run(() => api('server:set', patch), (r) => ok || (r.restartRequired ? 'Saved. Restart the server to apply.' : 'Saved'))
    const lock = !can && h('p', { class: 'note' }, 'You are signed in from another device. Network and install settings can only be changed on the server machine, unless it allows admin actions from other devices.')
    const out = []

    out.push(h('div', { class: 'card' },
      h('div', null, h('b', null, `ShinYomi ${st.version}`), ` is listening on ${st.listening}`),
      h('div', { class: 'note', style: { marginTop: 6 } }, st.lanUrls.length ? ['Open it from other devices at: ', ...st.lanUrls.flatMap((u) => [h('code', null, u), ' '])] : 'Only this computer can connect right now.'),
      st.restartRequired && h('div', { class: 'note', style: { marginTop: 6, color: 'var(--danger, #ff8a8a)' } }, 'Saved settings (address or port) are not active yet. Restart the server.'),
      h('div', { style: { display: 'flex', gap: 8, marginTop: 12, flexWrap: 'wrap' } },
        can && h('button', { class: 'btn', onclick: () => run(async () => { await api('server:restart'); await new Promise((r) => setTimeout(r, 2500)); location.reload() }, 'Restarting…') }, icon('sync', 18), 'Restart server'),
        st.you.signedIn && h('button', { class: 'btn', onclick: async () => { await fetch('/logout', { method: 'POST' }); location.href = '/login' } }, 'Sign out of this device')),
      lock))

    out.push(h('h3', { style: { margin: '22px 0 6px' } }, 'Who can connect'))
    out.push(row('Allow other devices on your network', c.hasPassword ? 'Phones, tablets and other computers can open ShinYomi in a browser and sign in with the password.' : 'Set a password first.', sw(c.host !== '127.0.0.1' && c.host !== 'localhost', (on) => set({ host: on ? '0.0.0.0' : '127.0.0.1' })) ))
    out.push(row('Password', c.hasPassword ? 'Set. Other devices must sign in with it.' : 'Not set. Required before other devices can connect.', h('div', { style: { display: 'flex', gap: 8 } },
      h('button', { class: 'btn', onclick: () => { const p = prompt('New password (at least 8 characters)'); if (p) run(() => api('server:setPassword', { password: p }), 'Password changed. Devices must sign in again.') } }, c.hasPassword ? 'Change' : 'Set password'),
      c.hasPassword && c.host === '127.0.0.1' && h('button', { class: 'btn danger', onclick: () => run(() => api('server:setPassword', { password: '' }), 'Password removed') }, 'Remove'))))
    out.push(row('Port', 'Keep it fixed so bookmarks and the launcher keep working', text(String(c.port), '7802', (v) => set({ port: parseInt(v, 10) || 7802 }), 90)))
    out.push(row('Allowed host names', 'Only needed behind a reverse proxy or with your own domain, comma separated. IP addresses and this machine’s name always work.', text(c.allowedHosts.join(', '), 'shinyomi.example.com', (v) => set({ allowedHosts: v.split(',').map((s) => s.trim()).filter(Boolean) }), 260)))
    out.push(row('Ask for the password on this computer too', null, sw(c.localNeedsPassword, (v) => set({ localNeedsPassword: v }))))
    out.push(row('Allow admin actions from other devices', 'Lets signed-in devices change library folders, install extensions and run mpv on the server. Off is safer.', sw(c.remoteAdmin, (v) => set({ remoteAdmin: v }))))
    out.push(h('p', { class: 'note' }, 'ShinYomi speaks plain HTTP. Use it on a network you trust, or put it behind a reverse proxy that adds HTTPS before exposing it to the internet.'))

    out.push(h('h3', { style: { margin: '22px 0 6px' } }, 'Desktop app'))
    if (!local) out.push(h('p', { class: 'note' }, 'Installing is done on the server machine itself.'))
    else {
      out.push(row('Install as app', 'Adds a launcher to your app menu that starts the server and opens ShinYomi in its own window (window type chosen below). Optional: start the server when you log in.', h('div', { style: { display: 'flex', gap: 8 } },
        h('button', { class: 'btn primary', onclick: () => run(async () => (await api('server:install', { autostart: c.autostart, windowMode: c.windowMode })).log.join('\n'), (log) => (alert(log), 'Installed')) }, inst.desktop ? 'Reinstall / update' : 'Install'),
        inst.desktop && h('button', { class: 'btn danger', onclick: () => confirm('Remove the launcher and service? Your data stays.') && run(async () => { const r = await api('server:uninstall'); if (r.stopping) { box.replaceChildren(h('p', { class: 'note' }, 'Uninstalled. The installed server is stopping, so this window will stop working. Your library data and settings were not touched. You can close it.')); box.dataset.gone = '1' } return r.log.join('\n') }, (log) => (alert(log), 'Removed')) }, 'Uninstall'))))
      out.push(row('Start server when I log in', inst.systemd ? 'Applied the next time you install or reinstall.' : 'systemd user services were not found; an autostart entry is used instead.', sw(c.autostart, (v) => set({ autostart: v }, 'Saved. Reinstall to apply.'))))
    }
    const mode = ['browser', 'tabs', 'electron'].includes(c.windowMode) ? c.windowMode : 'native'
    const modes = [['native', 'App window, maximized (no tabs)'], ['tabs', 'Browser window, maximized (with tabs)'], ['electron', 'Electron window'], ['browser', 'Normal browser tab']]
    out.push(row('Window type', mode === 'browser' ? 'ShinYomi opens as a tab in your default browser.' : (st.browsers.length ? 'ShinYomi opens in its own window using your installed browser as the engine: no tabs or address bar, and a real Wayland window on Wayland sessions.' : 'No Chromium-based browser found. Install Chromium, Brave, Chrome, Vivaldi or Edge for the app window; until then your default browser is used.'),
      h('select', { class: 'input', style: { width: 'auto', minWidth: 250 }, onchange: (e) => set({ windowMode: e.target.value }, 'Saved. Applies the next time you open the app.') }, modes.map(([v, l]) => h('option', { value: v, selected: v === mode }, l)))))
    if (mode === 'native') {
      out.push(row('Browser for the app window', st.browsers.length ? 'Any Chromium-based browser works. Needs H.264/AAC support for video.' : 'None found.', h('select', { class: 'input', style: { width: 'auto', minWidth: 150 }, onchange: (e) => set({ browser: e.target.value }) }, [['auto', 'Automatic'], ...st.browsers.map((b) => [b, b])].map(([v, l]) => h('option', { value: v, selected: v === c.browser }, l)))))
      out.push(row('Extra browser flags', 'For example --enable-features=VaapiVideoDecoder', text(c.browserFlags, '', (v) => set({ browserFlags: v }), 260)))
    }

    out.push(h('h3', { style: { margin: '22px 0 6px' } }, 'Servers'))
    out.push(h('p', { class: 'note' }, 'Use ShinYomi from a server running on another machine (yours, or one you were given access to). The app window then opens that server instead of starting a local one.'))
    const list = [{ name: 'local', url: st.localUrl, own: true }, ...c.remotes]
    for (const r of list) out.push(h('div', { class: 's-row' }, h('div', null, h('b', null, r.own ? 'This computer' : r.name), h('div', { class: 'd' }, r.url)),
      h('div', { style: { display: 'flex', gap: 8, alignItems: 'center' } },
        c.profile === r.name ? h('span', { class: 'note' }, 'Opens by default') : local && h('button', { class: 'btn', onclick: () => set({ profile: r.name }, 'Default server changed') }, 'Make default'),
        local && h('button', { class: 'btn', onclick: () => run(() => api('server:openRemote', { name: r.name }), 'Opening…') }, 'Open'),
        !r.own && can && h('button', { class: 'ibtn', style: { width: 30, height: 30 }, title: 'Remove', onclick: () => set({ remotes: c.remotes.filter((x) => x.name !== r.name), profile: c.profile === r.name ? 'local' : c.profile }, 'Removed') }, icon('x', 16)))))
    if (can) {
      const n = text('', 'Name', () => {}, 130), u = text('', 'http://192.168.1.20:7802/', () => {}, 260)
      out.push(h('div', { style: { display: 'flex', gap: 8, marginTop: 10, flexWrap: 'wrap' } }, n, u,
        h('button', { class: 'btn primary', onclick: () => { if (!n.value.trim() || !u.value.trim()) return toast('Enter a name and an address', true); set({ remotes: [...c.remotes, { name: n.value.trim(), url: u.value.trim() }] }, 'Server added') } }, 'Add server')))
    }
    box.replaceChildren(...out)
  }
  load()
  return box
}
