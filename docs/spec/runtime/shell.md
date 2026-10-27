# Shell

The service worker every web build emits; embedded owns the origin's, with no flag and no API.

## Emitted

Every bundler the unplugin serves (Vite, Rollup, Rolldown, webpack, Rspack, esbuild) emits
`convex-embedded-sw.js` at the build's base, precaching every written file but source maps, paths
with a `.` segment (`.vite/manifest.json`) and precompressed copies (`x.br`, `x.gz`). Metro emits
none.

## Registered

The browser client registers it with `updateViaCache: "none"` once its runtime's open settles, so the
precache never contends with the pack's first placement.

## Vite

Written after every environment and every other `buildApp` hook, a prerender's included, over each
browser environment's output; a single-environment `build()` writes it once the bundle is on disk.

## Dev

A dev server or watch build emits none and unregisters an earlier one.

## Esbuild

esbuild hides watch and serve from plugins (evanw/esbuild#2823), so every esbuild build emits it and
a page there runs the build before last until Update.

## Serving

Precached files come from the cache; a navigation goes to the network, then the precached page or the
HTML entry; everything else, Convex included, only to the network.

## Atomic

The cache is named by its files' content; a build installs all of it or none.

## Update

A new build's worker takes over once installed and deletes the old cache: open pages keep their code,
the next load runs the new build, no build waits for tabs to close.

## Cold

Loaded once online, the app starts in a fresh browser process with no network or server, reads its
device's data, and writes reach the deployment on reconnect.
