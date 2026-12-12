// Built-in fonts and icon sets (files live in renderer/plugins/). Generated from the bundled packages; each folder carries its licence.
export const FONTS = [
 {
  "id": "inter",
  "name": "Inter",
  "family": "Inter Variable",
  "stack": "'Inter Variable', system-ui, sans-serif",
  "kind": "Sans",
  "license": "OFL-1.1"
 },
 {
  "id": "nunito",
  "name": "Nunito",
  "family": "Nunito Variable",
  "stack": "'Nunito Variable', system-ui, sans-serif",
  "kind": "Rounded",
  "license": "OFL-1.1"
 },
 {
  "id": "lexend",
  "name": "Lexend",
  "family": "Lexend Variable",
  "stack": "'Lexend Variable', system-ui, sans-serif",
  "kind": "Readable",
  "license": "OFL-1.1"
 },
 {
  "id": "outfit",
  "name": "Outfit",
  "family": "Outfit Variable",
  "stack": "'Outfit Variable', system-ui, sans-serif",
  "kind": "Geometric",
  "license": "OFL-1.1"
 },
 {
  "id": "manrope",
  "name": "Manrope",
  "family": "Manrope Variable",
  "stack": "'Manrope Variable', system-ui, sans-serif",
  "kind": "Modern",
  "license": "OFL-1.1"
 },
 {
  "id": "poppins",
  "name": "Poppins",
  "family": "Poppins",
  "stack": "'Poppins', system-ui, sans-serif",
  "kind": "Geometric",
  "license": "OFL-1.1"
 },
 {
  "id": "merriweather",
  "name": "Merriweather",
  "family": "Merriweather Variable",
  "stack": "'Merriweather Variable', serif",
  "kind": "Serif",
  "license": "OFL-1.1"
 },
 {
  "id": "jetbrains-mono",
  "name": "JetBrains Mono",
  "family": "JetBrains Mono Variable",
  "stack": "'JetBrains Mono Variable', ui-monospace, monospace",
  "kind": "Monospace",
  "license": "OFL-1.1"
 },
 {
  "id": "atkinson",
  "name": "Atkinson Hyperlegible",
  "family": "Atkinson Hyperlegible",
  "stack": "'Atkinson Hyperlegible', system-ui, sans-serif",
  "kind": "Readable",
  "license": "OFL-1.1"
 },
 {
  "id": "opendyslexic",
  "name": "OpenDyslexic",
  "family": "OpenDyslexic",
  "stack": "'OpenDyslexic', system-ui, sans-serif",
  "kind": "Readable",
  "license": "OFL-1.1"
 }
]
export const ICON_SETS = [
  {"id":"lucide","name":"Lucide","license":"ISC","names":["back","book","bookmark","bulb","calendar","chart","check","chevD","chevL","chevR","clock","compass","dots","download","external","eye","eyeoff","film","filter","folder","fsExit","fullscreen","fwd10","grid","heart","home","image","info","layers","library","link","list","manga","menu","minus","mute","novel","pause","pip","play","playCircle","plus","puzzle","replay10","rss","rtl","search","share","shuffle","skipB","skipF","sliders","sortDown","sortUp","speed","star","sync","text","trash","user","volume","volumeLow","wifi","x"]},
  {"id":"tabler","name":"Tabler","license":"MIT","names":["back","book","bookmark","bulb","calendar","chart","check","chevD","chevL","chevR","clock","compass","dots","download","external","eye","eyeoff","film","filter","folder","fsExit","fullscreen","fwd10","grid","heart","home","image","info","layers","library","link","list","manga","menu","minus","mute","novel","pause","pip","play","playCircle","plus","puzzle","replay10","rss","rtl","search","share","shuffle","skipB","skipF","sliders","sortDown","sortUp","speed","star","sync","text","trash","user","volume","volumeLow","wifi","x"]},
  {"id":"phosphor","name":"Phosphor","license":"MIT","names":["back","book","bookmark","bulb","calendar","chart","check","chevD","chevL","chevR","clock","compass","dots","download","external","eye","eyeoff","film","filter","folder","fsExit","fullscreen","fwd10","grid","heart","home","image","info","layers","library","link","list","manga","menu","minus","mute","novel","pause","pip","play","playCircle","plus","puzzle","replay10","rss","rtl","search","share","shuffle","skipB","skipF","sliders","sortDown","sortUp","speed","star","sync","text","trash","user","volume","volumeLow","wifi","x"]},
  {"id":"material","name":"Material Symbols","license":"Apache-2.0","names":["back","book","bookmark","bulb","calendar","chart","check","chevD","chevL","chevR","clock","compass","dots","download","external","eye","eyeoff","film","filter","folder","fsExit","fullscreen","fwd10","grid","heart","home","image","info","layers","library","link","list","manga","menu","minus","mute","novel","pause","pauseFill","pip","play","playCircle","playFill","plus","puzzle","replay10","rss","rtl","search","share","shuffle","skipB","skipF","sliders","sortDown","sortUp","speed","star","sync","text","trash","user","volume","volumeLow","wifi","x"]}]

// Per-device choices (localStorage, like the colour theme); theme-boot.js applies the font before first paint.
export const chosenFont = () => { try { return localStorage.getItem('ds.font') || '' } catch { return '' } }
export const chosenIconSet = () => { try { return localStorage.getItem('ds.iconset') || '' } catch { return '' } }
export function applyFont(id) {
  const f = FONTS.find((x) => x.id === id)
  try { f ? (localStorage.setItem('ds.font', f.id), localStorage.setItem('ds.fontStack', f.stack)) : (localStorage.removeItem('ds.font'), localStorage.removeItem('ds.fontStack')) } catch {}
  if (f) { if (!document.getElementById('ds-fonts')) document.head.append(Object.assign(document.createElement('link'), { id: 'ds-fonts', rel: 'stylesheet', href: 'plugins/fonts/fonts.css' })); document.documentElement.style.setProperty('--font', f.stack) }
  else document.documentElement.style.removeProperty('--font')
}
