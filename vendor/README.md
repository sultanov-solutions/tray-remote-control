# Vendored code

`../ui/vendor/` holds [xterm.js](https://github.com/xtermjs/xterm.js) 6.0.0 and its fit addon 0.11.0
(MIT, licence texts next to them), built into the file window's console.

`../ui/vendor/Inter.woff2` is the [Inter](https://github.com/rsms/inter) 4.1 variable font
(`web/InterVariable.woff2`, SIL OFL 1.1, `LICENSE-Inter`), cut to Latin and Cyrillic with
`pyftsubset --name-IDs="*"` (the licence stays in the font's name table). It is embedded into every
window page as the main font. Rebuilt with:
`pyftsubset InterVariable.woff2 --name-IDs="*" --flavor=woff2 --layout-features="kern,liga,calt,ccmp,locl,mark,mkmk,tnum,case" --unicodes="U+0000-00FF,U+0131,U+0152-0153,U+02C6,U+02DA,U+02DC,U+0400-04FF,U+2000-206F,U+20AC,U+20BD,U+2116,U+2122,U+2190-2199,U+2212,U+2026,U+2318,U+25B2-25BC,U+2713" --output-file=Inter.woff2`.

`../ui/vendor/novnc.js` is [noVNC](https://github.com/novnc/noVNC) 1.7.0 (MPL 2.0, with pako, MIT and
Zlib; `LICENSE-novnc`), the VNC client of the screen window, unmodified and bundled into one module.
Rebuilt in a folder with `npm pack @novnc/novnc@1.7.0` unpacked:
`echo 'export { default } from "./package/core/rfb.js";' > entry.js && npx esbuild@0.28.2 entry.js --bundle --minify --format=esm --target=es2022 --charset=utf8 --legal-comments=none --outfile=novnc.js`.

`drag/` is the [drag](https://crates.io/crates/drag) crate 2.1.1 by CrabNebula Ltd.
(<https://github.com/crabnebula-dev/drag-rs>), licensed MIT OR Apache-2.0 - the licence texts are
in that folder. It starts a native drag of files out of a window.

It is kept here instead of being a normal dependency for one reason: the published version is
built against gtk 0.18, while this project is on gtk 0.19 and two versions of the GTK bindings
cannot be linked together. Two changes were made: the version of the `gdk`, `gdkx11` and `gtk`
dependencies in `Cargo.toml`, and one import path in `src/platform_impl/gtk/mod.rs`. Once the upstream crate moves to gtk 0.19 this folder can go.

`LICENSE-kubectl` is the licence (Apache License 2.0) of [kubectl](https://kubernetes.io), which
ships next to the program for the Kubernetes clusters. kubectl itself is not stored in the
repository: `packaging/fetch-kubectl.sh` downloads the release pinned in
`packaging/kubectl.sha256` from dl.k8s.io and refuses a file whose SHA-256 differs.
