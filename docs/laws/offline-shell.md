# Offline shell

An app built with embedded loads with no network once it has loaded once; there is no flag and
no API. Every bundler the unplugin adapter serves (Vite, Rollup, Rolldown, webpack, Rspack,
esbuild) emits `convex-embedded-sw.js` at the build's base, precaching every file the build
wrote but source maps and paths with a segment starting `.` (Vite's `.vite/manifest.json`) (the HTML entry, the hashed JS and CSS, the workers and the WASM), and the
browser `ConvexEmbeddedClient` registers it with `updateViaCache: "none"` once its local
runtime's open settles (ready or failed), so the precache never contends with the device pack's
first placement for the network. Embedded owns the
origin's service worker. Vite writes it when the app's build ends, after every environment and
every other `buildApp` hook (a prerender's included, whatever the order the app lists its
plugins in), over the files then under each browser environment's output directory: the public
directory's among them, and a precompressed copy (`x.br` or `x.gz` beside `x`) left out, which
the server answers `x` with and the browser never asks for. Vite's single-environment `build()`
runs no `buildApp`: it writes the shell as the bundle closes, once its output is on disk. A dev server
or watch build emits none, and its client unregisters one an earlier build left, so nothing
answers its modules but the dev server. esbuild tells a plugin
nothing of watch or serve (its `PluginBuild` names neither; evanw/esbuild#2823), so every esbuild
build, `context().watch()` and `serve()` included, emits the shell, and a page there runs the
build before last until the new build's worker takes over (Update). Metro builds native
apps and has no service worker.

| Law     | Guarantee                                                                                                                                                                                                                 |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Serving | A precached file is answered from the cache. A navigation goes to the network and, when that fails, to the precached page at its URL or the HTML entry. Everything else, Convex traffic included, is the network's alone. |
| Atomic  | The cache is named by the content of every file it holds; a new build installs its whole cache or none.                                                                                                                   |
| Update  | A new build's worker takes over as soon as its cache is installed and deletes the old one: a page already open keeps the code it loaded, and the next load runs the new build. No build waits for every tab to close.     |
| Cold    | Loaded once online, the app starts again in a fresh browser process with no network and no server, reads what its device holds, and a write made then reaches the deployment once it reconnects.                          |
