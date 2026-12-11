// Favourites (with categories) and reading / watching history.
import { api, h, icon, menu, toast, titleOf, coverOf, S } from './core.js'

export const favKey = (mode, id) => `${mode}:${id}`

// ---- category types ------------------------------------------------------------------------------------------------------------------
// A category has a type: 'any' (every mode), 'anime', 'manga', 'novel', or none = Auto (follows its titles; an empty one is guessed from its
// name). This mirrors the Android app's category "media tag", so a category keeps its type when it travels through cloud sync or a backup.
export const CAT_TYPES = [['', 'Auto'], ['any', 'Any'], ['anime', 'Anime'], ['manga', 'Manga'], ['novel', 'Novels']]
const NAME_HINTS = [[/anime|\btv\b|movie|\bova\b|donghua|cartoon|series/, 'anime'], [/novel|\bln\b|epub|prose/, 'novel'], [/manga|manhwa|manhua|webtoon|comic|doujin|h-?manga|h-?manhwa/, 'manga']]
export function catTag(c, items) {
  if (c.tag) return c.tag
  const modes = new Set((items || []).filter((i) => (i.cats || []).includes(c.id)).map((i) => i.mode))
  if (modes.size === 1) return [...modes][0]
  if (modes.size > 1) return 'any'
  const n = String(c.name || '').toLowerCase()
  return NAME_HINTS.find(([re]) => re.test(n))?.[1] || 'any'
}
// The categories that belong in `mode` ('all' shows every one). Never empty: a library always has somewhere to put a title.
export function catsFor(d, mode) {
  if (!mode || mode === 'all') return d.categories
  const own = d.categories.filter((c) => { const t = catTag(c, d.items); return t === 'any' || t === mode })
  return own.length ? own : d.categories.slice(0, 1)
}
export const favItem = (media, mode) => ({ key: favKey(mode, media.id), mode, id: media.id, title: titleOf(media), cover: coverOf(media) })

// Heart menu: tick the categories a title belongs to. Ticking none removes it from Favourites.
export async function favMenu(anchor, media, mode, onChange) {
  const d = await api('fav:list')
  const item = favItem(media, mode)
  let cats = new Set(d.items.find((x) => x.key === item.key)?.cats || [])
  const shown = catsFor(d, mode)
  const items = () => shown.map((c) => ({ label: c.name, icon: cats.has(c.id) ? 'check' : 'plus', keep: true, run: async () => {
    cats.has(c.id) ? cats.delete(c.id) : cats.add(c.id)
    await api('fav:set', { item, cats: [...cats] }); onChange?.(cats.size > 0)
    toast(cats.size ? 'Saved to Favourites' : 'Removed from Favourites')
  } }))
  if (shown.length === 1) { // one category: the heart just toggles it
    cats = cats.size ? new Set() : new Set([shown[0].id])
    await api('fav:set', { item, cats: [...cats] }); onChange?.(cats.size > 0)
    return toast(cats.size ? 'Added to Favourites' : 'Removed from Favourites')
  }
  menu(anchor, items())
}
export const isFav = async (media, mode) => (await api('fav:list').catch(() => ({ items: [] }))).items.some((x) => x.key === favKey(mode, media.id))

// One history row per title (the latest chapter / episode), written whenever something is read or watched. Incognito skips it.
export function recordHistory({ media, mode, number, label }) {
  if (!media || S.settings.incognito) return
  api('history:add', { entry: { key: favKey(mode, media.id), mode, id: media.id, title: titleOf(media), cover: coverOf(media), number: number ?? null, label: label || '' } }).catch(() => {})
}
