# Theme packs (draft)

Planned, not implemented yet. This page describes the intended format so the built-in Shinkai and Yomi themes and community themes use the same one.

A theme pack is a skin on top of the shared colour palettes in `theme.css`.

```plaintext
my-theme.zip
├── manifest.json   # id, name, version, author, type, license
├── shell.css       # shell styling (the Shinkai or Yomi shapes)
├── splash.css / splash.js
├── logo.svg, icons/*.svg
└── fonts/*.woff2   # each font needs a license entry in the manifest
```

Safety rules for community packs:

- Local files only. No `@import` or `url()` pointing at the internet, no JavaScript in CSS-only packs.
- SVG icons are sanitised before use (the extension engine already has `extjs/sanitize.js`).
- Fonts must declare a license.

A registry repository would hold an `index.json` listing the packs; the app's Browse tab reads it, submissions arrive as pull requests, and an Action validates every pack.
