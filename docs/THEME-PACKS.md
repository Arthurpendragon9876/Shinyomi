# Theme packs

A theme pack is the *look* of ShinYomi: shapes and fonts, icons, the startup screen, the name shown in the window. Two ship with the app
(**ShinYomi** and **Yomi**, in `renderer/themes/`); anyone can make more and share them as a `.zip`.

Colour themes (the 13 Material palettes in Settings > Appearance) are separate and work with every pack.

## Structure

```
my-pack/
  manifest.json
  skin.css          paint: overrides the app's CSS variables and rules
  splash.css        startup screen styles
  assets/icon.png   app icon (sidebar, tab, About)
  assets/logo.png   logo shown on the startup screen
  fonts/Nunito.woff2
  icons/home.svg    optional icon overrides
```

### manifest.json

| key | meaning |
| --- | --- |
| `id` | 2-40 chars: `a-z`, `0-9`, `-`. Must not clash with a built-in pack |
| `name`, `version`, `author`, `license`, `description` | shown in Settings > Plugins > UI |
| `appName` | what the app calls itself while the pack is active (window title, preferences, startup text) |
| `skin` | stylesheet loaded after the app's own CSS |
| `splash.css`, `splash.text`, `splash.logo` | startup screen: your CSS plus the word and logo. `splash.minMs` / `holdMs` / `removeMs` tune timing |
| `layout.nav` | `rail` (icons) or `pane` (icons that expand to labels with a menu button) |
| `layout.poster` | `overlay` (title on the cover) or `below` (title and details under the cover) |
| `icon`, `logo` | image files in the pack |
| `icons` | `{ "home": "icons/home.svg", ... }` replaces built-in icons; drawn as a mask so they follow the text colour |

Fonts are declared in your own CSS: `@font-face { font-family: "Nunito"; src: url("fonts/Nunito.woff2") }`, then `:root { --font: "Nunito", system-ui, sans-serif }`.
Useful variables: `--font`, `--r-s`, `--r-m`, `--r-l` (corner radii), `--sidebar-w`, `--pad`. Read `renderer/themes/yomi/skin.css` for a complete example.

## What a pack may not do

Packs are untrusted, so the server checks them on install and rejects the whole pack on the first problem:

* no scripts of any kind, and no `splash.html` (only built-in packs may ship markup)
* CSS: no `@import`, no `image-set()`, no `expression()`; `url()` only to a file inside the pack or a `data:` png/jpeg/webp/gif/font; backslash escapes only inside quoted strings (`content: "\2713"` is fine)
* SVG: no `<script>`, `<foreignObject>`, event handlers or links to anything outside the file
* files: css, json, png, jpg, webp, gif, svg, woff, woff2, ttf, otf, txt, md; no hidden files; at most 200 files, 8 MB each, 24 MB total
* image and font files must really be what their extension says

The goal: installing a pack can change how the app looks, never what it does and never contact the internet.
Fonts need a licence that allows redistribution; put it in `license` and include the licence text in the pack.

## Installing

Settings > Plugins > UI > *Install a community pack*, then choose the `.zip` (the manifest may be at the top of the zip or inside a single folder).
"Use on this device" stores the choice in a cookie, so your phone and the server's own window can use different packs; "Make default" sets
what devices without their own choice get (`themePack` in `server.json`). Installing and the default need the server machine, or
*Allow admin actions from other devices*. Installed packs live in `<data folder>/themes/<id>/`.

To try the example: `cd examples/sakura-pack && zip -r ../sakura.zip .`
