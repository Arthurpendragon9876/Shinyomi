import { h, icon, api, go, sheet, toast, segmented, clear } from '../core.js'
import { itemCard, resetCovers } from '../ext-ui.js'
import { CAT_TYPES, catTag, catsFor } from '../library-data.js'

const MODES = [['all', 'All'], ['anime', 'Anime'], ['manga', 'Manga'], ['novel', 'Novels']]
const MODE_KEY = 'ds.favMode', CAT_KEY = 'ds.favCat', HIDE_ALL_KEY = 'ds.favHideAll', BY_MODE_KEY = 'ds.favByMode'
const ls = { get: (k) => { try { return localStorage.getItem(k) } catch { return null } }, set: (k, v) => { try { localStorage.setItem(k, v) } catch { /* private mode */ } } }

// /favourites  Titles you hearted, sorted into categories (Yugen's Favourites screen).
// The mode switch (All / Anime / Manga / Novels) decides which categories are listed: each category has a type, so "Manhwa" does not show up
// while you are looking at anime. Types come from the Android app's category tag when a library was imported or synced from it.
export async function favourites() {
  let d = await api('fav:list')
  const flag = (k, def) => (ls.get(k) == null ? def : ls.get(k) === '1')
  let hideAll = flag(HIDE_ALL_KEY, false), byMode = flag(BY_MODE_KEY, true)
  const modes = () => (hideAll ? MODES.filter(([m]) => m !== 'all') : MODES)
  let mode = modes().some(([m]) => m === ls.get(MODE_KEY)) ? ls.get(MODE_KEY) : modes()[0][0]
  const cats = () => (byMode ? catsFor(d, mode) : d.categories)
  // the category you were in comes back when you return from a title
  let cat = cats().some((c) => c.id === ls.get(CAT_KEY)) ? ls.get(CAT_KEY) : cats()[0].id
  const tabs = h('div', { class: 'tabs', style: { marginBottom: '16px' } })
  const grid = h('div', { class: 'grid' })
  const inMode = (i) => !byMode || mode === 'all' || i.mode === mode
  const draw = () => {
    const list = cats()
    if (!list.some((c) => c.id === cat)) cat = list[0].id
    ls.set(CAT_KEY, cat)
    const count = (id) => d.items.filter((i) => i.cats.includes(id) && inMode(i)).length
    tabs.replaceChildren(...list.map((c) => h('div', { class: 'tab' + (c.id === cat ? ' on' : ''), onclick: () => ((cat = c.id), ls.set(CAT_KEY, cat), draw()) }, `${c.name} (${count(c.id)})`)))
    const items = d.items.filter((i) => i.cats.includes(cat) && inMode(i)).sort((a, b) => b.at - a.at)
    clear(grid)
    if (!items.length) return grid.replaceChildren(h('div', { class: 'empty', style: { gridColumn: '1/-1' } }, h('h3', null, 'Nothing here yet'), h('p', null, 'Tap the heart on a title’s page to add it to this category.')))
    grid.append(...items.map((i) => itemCard(i, () => go(`/media/${i.mode}/${i.id}`))))
  }
  const manage = () => {
    // Edit every category (all modes), whatever the current filter shows.
    let edit = d.categories.map((c) => ({ ...c, tag: c.tag || '' }))
    const list = h('div')
    const drawList = () => list.replaceChildren(...edit.map((c, k) => h('div', { class: 's-row', style: { gap: '8px', flexWrap: 'wrap' } },
      h('input', { class: 'input', value: c.name, style: { maxWidth: '220px' }, oninput: (e) => (c.name = e.target.value) }),
      h('select', { class: 'input', style: { maxWidth: '130px' }, title: 'Which mode lists this category', onchange: (e) => (c.tag = e.target.value) },
        CAT_TYPES.map(([v, label]) => h('option', { value: v, selected: v === c.tag }, v === '' ? `Auto (${typeLabel(catTag({ ...c, tag: '' }, d.items))})` : label))),
      h('button', { class: 'btn danger', disabled: edit.length < 2, title: 'Delete category', onclick: () => (edit.splice(k, 1), drawList()) }, icon('trash', 18)))))
    drawList()
    const close = sheet({ title: 'Categories', body: h('div', null,
      h('p', { class: 'note', style: { marginBottom: '10px' } }, 'The type decides where a category is listed. Auto follows the titles inside it.'),
      list,
      h('div', { style: { display: 'flex', gap: '8px', marginTop: '14px' } },
        h('button', { class: 'btn', onclick: () => (edit.push({ id: 'c' + Date.now().toString(36), name: 'New category', tag: mode === 'all' ? '' : mode }), drawList()) }, icon('plus', 18), 'Add category'),
        h('button', { class: 'btn primary', onclick: async () => { try { await api('fav:categories', { categories: edit.map((c) => ({ id: c.id, name: c.name, tag: c.tag || null })) }); d = await api('fav:list'); close(); draw() } catch (e) { toast(e.message, true) } } }, 'Save'))) })
  }
  const seg = h('div')
  const drawModes = () => seg.replaceChildren(segmented(modes(), mode, (m) => ((mode = m), ls.set(MODE_KEY, m), draw())))
  const viewOptions = () => {
    const row = (label, note, get, set) => h('label', { class: 's-row', style: { gap: '12px', cursor: 'pointer', alignItems: 'flex-start' } },
      h('input', { type: 'checkbox', checked: get(), style: { marginTop: '4px' }, onchange: (e) => set(e.target.checked) }),
      h('div', null, h('b', null, label), h('div', { class: 'note' }, note)))
    sheet({ title: 'View', body: h('div', null,
      row('Hide the All tab', 'Only Anime, Manga and Novels are listed at the top.', () => hideAll, (v) => {
        hideAll = v; ls.set(HIDE_ALL_KEY, v ? '1' : '0')
        if (!modes().some(([m]) => m === mode)) { mode = modes()[0][0]; ls.set(MODE_KEY, mode) }
        drawModes(); draw()
      }),
      row('Only show categories for the current mode', 'Turn off to list every category in every mode.', () => byMode, (v) => { byMode = v; ls.set(BY_MODE_KEY, v ? '1' : '0'); drawModes(); draw() })) })
  }
  // pull the latest from sync storage's local copy and load every cover again
  const refresh = async (e) => {
    const btn = e?.currentTarget; btn?.setAttribute('disabled', '')
    resetCovers()
    try { await api('cover:refresh').catch(() => {}); d = await api('fav:list') } catch (err) { toast(err.message, true) }
    draw(); btn?.removeAttribute('disabled'); toast('Favourites refreshed')
  }
  drawModes(); draw()
  // covers imported from Android are plain addresses some hosts refuse; the server re-routes them through the source's image proxy, once
  api('cover:refresh').then(async (r) => { if (r?.changed) { d = await api('fav:list'); draw() } }).catch(() => {})
  return h('div', { class: 'page' },
    h('h1', { class: 'page-title' }, 'Favourites', h('span', { style: { marginLeft: 'auto', display: 'flex', gap: '8px' } }, h('button', { class: 'btn', title: 'Reload favourites and covers', onclick: refresh }, icon('sync', 18), 'Refresh'), h('button', { class: 'btn', onclick: viewOptions }, icon('eye', 18), 'View'), h('button', { class: 'btn', onclick: manage }, icon('gear', 18), 'Categories'))),
    h('div', { class: 'filters', style: { marginBottom: '14px' } }, seg),
    tabs, grid)
}

const typeLabel = (t) => (CAT_TYPES.find(([v]) => v === t) || [0, 'Any'])[1]
