import { h, icon, api, go, sheet, toast, segmented, clear } from '../core.js'
import { itemCard } from '../ext-ui.js'
import { CAT_TYPES, catTag, catsFor } from '../library-data.js'

const MODES = [['all', 'All'], ['anime', 'Anime'], ['manga', 'Manga'], ['novel', 'Novels']]
const MODE_KEY = 'ds.favMode'
const ls = { get: (k) => { try { return localStorage.getItem(k) } catch { return null } }, set: (k, v) => { try { localStorage.setItem(k, v) } catch { /* private mode */ } } }

// /favourites  Titles you hearted, sorted into categories (Yugen's Favourites screen).
// The mode switch (All / Anime / Manga / Novels) decides which categories are listed: each category has a type, so "Manhwa" does not show up
// while you are looking at anime. Types come from the Android app's category tag when a library was imported or synced from it.
export async function favourites() {
  let d = await api('fav:list')
  let mode = MODES.some(([m]) => m === ls.get(MODE_KEY)) ? ls.get(MODE_KEY) : 'all'
  const cats = () => catsFor(d, mode)
  let cat = cats()[0].id
  const tabs = h('div', { class: 'tabs', style: { marginBottom: '16px' } })
  const grid = h('div', { class: 'grid' })
  const inMode = (i) => mode === 'all' || i.mode === mode
  const draw = () => {
    const list = cats()
    if (!list.some((c) => c.id === cat)) cat = list[0].id
    const count = (id) => d.items.filter((i) => i.cats.includes(id) && inMode(i)).length
    tabs.replaceChildren(...list.map((c) => h('div', { class: 'tab' + (c.id === cat ? ' on' : ''), onclick: () => ((cat = c.id), draw()) }, `${c.name} (${count(c.id)})`)))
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
  draw()
  return h('div', { class: 'page' },
    h('h1', { class: 'page-title' }, 'Favourites', h('button', { class: 'btn', style: { marginLeft: 'auto' }, onclick: manage }, icon('gear', 18), 'Categories')),
    h('div', { class: 'filters', style: { marginBottom: '14px' } }, segmented(MODES, mode, (m) => ((mode = m), ls.set(MODE_KEY, m), draw()))),
    tabs, grid)
}

const typeLabel = (t) => (CAT_TYPES.find(([v]) => v === t) || [0, 'Any'])[1]
