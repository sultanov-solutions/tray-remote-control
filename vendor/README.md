# Vendored code

`../ui/vendor/` holds [xterm.js](https://github.com/xtermjs/xterm.js) 6.0.0 and its fit addon 0.11.0
(MIT, licence texts next to them), built into the file window's console.

`drag/` is the [drag](https://crates.io/crates/drag) crate 2.1.1 by CrabNebula Ltd.
(<https://github.com/crabnebula-dev/drag-rs>), licensed MIT OR Apache-2.0 - the licence texts are
in that folder. It starts a native drag of files out of a window.

It is kept here instead of being a normal dependency for one reason: the published version is
built against gtk 0.18, while this project is on gtk 0.19 and two versions of the GTK bindings
cannot be linked together. Two changes were made: the version of the `gdk`, `gdkx11` and `gtk`
dependencies in `Cargo.toml`, and one import path in `src/platform_impl/gtk/mod.rs`. Once the upstream crate moves to gtk 0.19 this folder can go.
