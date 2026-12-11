// Cloud sync UI, shared by Settings → Cloud sync and the first-run welcome flow.
import { h, icon, S, api, saveSettings, switchEl, toast } from './core.js'

export const SYNC_PROVIDERS = [
  { id: 'github', name: 'GitHub', desc: 'A private repository, created for you. Easiest to set up.', tag: '' },
  { id: 'dropbox', name: 'Dropbox', desc: 'Stored in the app’s own folder.', tag: '' },
  { id: 'onedrive', name: 'OneDrive', desc: 'Personal Microsoft accounts.', tag: '' },
  { id: 'webdav', name: 'WebDAV', desc: 'Nextcloud, ownCloud, a NAS.', tag: 'Self-hosted' },
]
const ago = (t) => { const s = Math.max(0, (Date.now() - t) / 1000); return s < 60 ? 'just now' : s < 3600 ? `${Math.floor(s / 60)} min ago` : s < 86400 ? `${Math.floor(s / 3600)} h ago` : `${Math.floor(s / 86400)} d ago` }
const open = (url) => window.open(url)

// Registration hints per provider: the public id each needs, where it is entered, and what to register.
const SETUP = {
  github: { key: 'clientId', label: 'GitHub OAuth client ID (optional)', note: 'Leave empty to sign in with a personal access token. A client ID (OAuth App with Device Flow enabled, scope repo) gives one-click sign-in.' },
  dropbox: { key: 'appKey', label: 'Dropbox app key', note: 'Create an app with “App folder” access, permissions files.content.read/write and account_info.read, and register the redirect URI http://127.0.0.1:53682/callback.' },
  onedrive: { key: 'clientId', label: 'Microsoft application (client) ID', note: 'Register an Entra app for personal accounts as a public client, redirect URI http://localhost (Mobile and desktop), permissions Files.ReadWrite.AppFolder, User.Read, offline_access.' },
}

// Rows with a Connect button each. `onConnected` runs once a provider finished signing in.
export function providerList({ onConnected } = {}) {
  const box = h('div', { class: 'sync-list', style: { display: 'grid', gap: 10 } })
  let openId = null, timer = null
  const stop = () => { clearInterval(timer); timer = null }
  const watch = () => {
    stop()
    timer = setInterval(async () => {
      if (!box.isConnected) return stop()
      const st = await api('sync:status').catch(() => null)
      if (!st) return
      if (st.signedIn && st.provider) { stop(); toast('Connected to ' + st.provider); onConnected?.(st) }
      else if (!st.pending) { stop(); if (st.error) toast(st.error, true); draw(st) }
    }, 1500)
  }
  const form = (p, st) => {
    const sc = SETUP[p.id], cfg = S.settings.sync?.[p.id] || {}
    const field = (ph, v = '', type = 'text') => h('input', { class: 'input', placeholder: ph, value: v, type })
    const wrap = h('div', { class: 'card', style: { display: 'grid', gap: 10, marginTop: 8 } })
    const go = (fn) => async (e) => { const b = e.currentTarget; b.disabled = true; try { await fn() } catch (err) { toast(err.message, true) } finally { b.disabled = false } }
    if (st.pending?.provider === p.id) {
      wrap.append(
        st.pending.userCode ? h('div', null, h('div', { class: 'note' }, 'Enter this code on GitHub:'), h('div', { style: { fontSize: 28, letterSpacing: 4, fontWeight: 700, margin: '6px 0' } }, st.pending.userCode)) : h('p', { class: 'note' }, 'Finish signing in in your browser. This window updates by itself.'),
        h('div', { style: { display: 'flex', gap: 8 } }, h('button', { class: 'btn', onclick: () => open(st.pending.url) }, icon('external', 16), 'Open sign-in page'), h('button', { class: 'btn', onclick: async () => { await api('sync:cancel'); openId = null; draw() } }, 'Cancel')))
      return wrap
    }
    if (p.id === 'webdav') {
      const url = field('https://cloud.example.com/remote.php/dav/files/you', cfg.url), user = field('User name', cfg.user), pw = field('Password (Nextcloud: an app password)', '', 'password')
      wrap.append(url, user, pw, h('p', { class: 'note' }, 'Files go in a DeepSync folder. Plain http is only accepted for hosts on your own network.'),
        h('div', null, h('button', { class: 'btn primary', onclick: go(async () => { await api('sync:signIn', { provider: 'webdav', url: url.value, user: user.value, password: pw.value }); toast('Connected'); onConnected?.(await api('sync:status')) }) }, 'Connect')))
      return wrap
    }
    const idField = sc && field(sc.label, cfg[sc.key] || '')
    if (idField) wrap.append(idField, h('p', { class: 'note' }, sc.note))
    const saveId = async () => { if (idField && idField.value.trim() !== (cfg[sc.key] || '')) await saveSettings({ sync: { [p.id]: { [sc.key]: idField.value.trim() } } }) }
    if (p.id === 'github') {
      const tok = field('Personal access token (repo scope)', '', 'password')
      wrap.append(h('div', { style: { display: 'flex', gap: 8, flexWrap: 'wrap' } }, h('button', { class: 'btn primary', onclick: go(async () => { await saveId(); const r = await api('sync:signIn', { provider: 'github' }); draw(await api('sync:status')); watch(); return r }) }, 'Sign in with GitHub')),
        tok, h('div', null, h('button', { class: 'btn', onclick: go(async () => { await api('sync:signIn', { provider: 'github', token: tok.value }); toast('Connected'); onConnected?.(await api('sync:status')) }) }, 'Use token')),
        h('p', { class: 'note' }, 'Create a token at github.com/settings/tokens (classic, scope repo). Sync only touches the private repo deepsync-sync.'))
    } else wrap.append(h('div', null, h('button', { class: 'btn primary', onclick: go(async () => { await saveId(); await api('sync:signIn', { provider: p.id }); draw(await api('sync:status')); watch() }) }, 'Sign in in browser')))
    return wrap
  }
  async function draw(st) {
    st ||= await api('sync:status')
    if (st.pending) openId = st.pending.provider
    box.replaceChildren(...SYNC_PROVIDERS.map((p) => h('div', null,
      h('div', { class: 's-row', style: { cursor: 'pointer' }, onclick: () => { openId = openId === p.id ? null : p.id; draw(st) } },
        h('div', null, h('b', null, p.name, p.tag && h('span', { class: 'chip', style: { marginLeft: 8 } }, p.tag)), h('div', { class: 'd' }, p.desc)),
        h('span', { class: 'btn sm' }, openId === p.id ? 'Close' : 'Connect')),
      openId === p.id && form(p, st))))
    if (st.pending) watch()
  }
  draw()
  return box
}

export function syncPane() {
  const box = h('div')
  let timer = null
  const draw = async () => {
    const st = await api('sync:status')
    const cfg = S.settings.sync || {}
    box.replaceChildren()
    if (!st.provider) {
      box.append(h('p', { class: 'note', style: { marginBottom: 14 } }, 'Keep favourites, history, progress and settings the same on every computer. One service at a time. Your tracker accounts, library folders and Java/mpv paths stay on each device.'),
        providerList({ onConnected: () => draw() }),
        h('p', { class: 'note', style: { marginTop: 14 } }, 'Desktop devices sync with each other. The Android app keeps its own sync format; bring an Android library over with Data & backup → Import Android backup.'))
      return
    }
    const name = SYNC_PROVIDERS.find((p) => p.id === st.provider)?.name || st.provider
    const last = st.last
    box.append(
      h('div', { class: 'card', style: { display: 'flex', gap: 14, alignItems: 'center', justifyContent: 'space-between' } },
        h('div', null, h('h3', { style: { fontSize: 18 } }, name), h('div', { class: 'note' }, st.account || 'Connected'),
          h('div', { class: 'note', style: { marginTop: 6 } }, st.syncing ? 'Syncing…' : last ? `Last sync ${ago(last.at)}: ${last.pulled} change${last.pulled === 1 ? '' : 's'} received${last.pushed ? ', your changes sent' : ''}.` : 'Not synced yet.'),
          last?.bridge && h('div', { class: 'note', style: { marginTop: 4 } }, `Yugen (Android): ${last.bridge.exported} title${last.bridge.exported === 1 ? '' : 's'} shared, ${last.bridge.pulled} change${last.bridge.pulled === 1 ? '' : 's'} received` + (last.bridge.skipped?.length ? `, ${last.bridge.skipped.length} not shareable (no source Android can open).` : '.'))),
        h('div', { style: { display: 'flex', gap: 8 } },
          h('button', { class: 'btn primary', disabled: st.syncing, onclick: async (e) => { e.currentTarget.disabled = true; try { const r = await api('sync:now'); toast(r.pulled ? `Synced, ${r.pulled} change${r.pulled === 1 ? '' : 's'} received` : 'Up to date'); if (r.pulled) window.dispatchEvent(new Event('ds:refresh')) } catch (err) { toast(err.message, true) } draw() } }, icon('sync', 16), 'Sync now'),
          h('button', { class: 'btn danger', onclick: async () => { await api('sync:signOut'); draw() } }, 'Sign out'))),
      st.error && h('div', { class: 'card', style: { marginTop: 10, borderColor: 'rgb(var(--danger))' } }, h('b', null, st.needsSignIn ? 'Sign in again to keep syncing' : 'Last sync failed'), h('div', { class: 'note' }, st.error),
        st.needsSignIn && h('button', { class: 'btn', style: { marginTop: 8 }, onclick: async () => { await api('sync:signOut'); draw() } }, 'Choose provider again')),
      h('div', { style: { height: 10 } }),
      h('div', { class: 's-row' }, h('div', null, h('b', null, 'Sync automatically'), h('div', { class: 'd' }, 'In the background while the app is open')), switchEl(cfg.auto !== false, async (v) => { await saveSettings({ sync: { auto: v } }); await api('sync:reschedule') })),
      h('div', { class: 's-row' }, h('div', null, h('b', null, 'Every'), h('div', { class: 'd' }, 'Minutes between background syncs')),
        (() => { const s = h('select', { class: 'input', style: { width: 'auto', minWidth: 120 } }, [5, 15, 30, 60].map((m) => h('option', { value: m, selected: m === (cfg.intervalMin || 15) }, `${m} min`))); s.onchange = async () => { await saveSettings({ sync: { intervalMin: Number(s.value) } }); await api('sync:reschedule') }; return s })()),
      h('p', { class: 'note', style: { marginTop: 10 } }, 'Each device writes only its own file and merges the others, newest change per item wins, deletions are remembered. Tokens are kept in the system keyring when there is one.'))
    if (st.syncing) { clearTimeout(timer); timer = setTimeout(() => box.isConnected && draw(), 1500) }
  }
  draw()
  return box
}
