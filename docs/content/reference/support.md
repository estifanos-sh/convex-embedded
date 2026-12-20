---
title: Support matrix
description: What each release runs on, what ships in it, and what is outside semver.
---

Every package of a release carries one version: the four npm packages
(`@estifanos-sh/convex-embedded`, its `darwin-arm64` and `linux-x64-gnu` platform packages and
`@estifanos-sh/convex-embedded-react-native`), the Android library and Gradle plugin
(`sh.estifanos.convex.embedded`) and the Swift package (`ConvexEmbedded`, one tag a release).
`node tools/build.ts publish` releases them together. Install matching versions of all you use.

Until 1.0 any release may change the API. After it, the [entrypoints outside semver](./exports.md#outside-semver)
still may, in any release.

## Hosts

| Host                | Ships in                                                      | Runs on                                                                                                                   | Needs                                                                                          |
| ------------------- | ------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| Browser             | the main package (a WebAssembly module)                       | a browser with OPFS synchronous access handles and WebAssembly SIMD, in a secure context                                  | `convex` ^1.51.0; a build through the Vite or unplugin adapter                                 |
| Node                | `-darwin-arm64` (addon and pack compiler)                     | macOS 15 or later on Apple silicon                                                                                        | Node 24 or later                                                                               |
| Node, build machine | `-linux-x64-gnu` (pack compiler only)                         | Linux x86-64 with glibc, to build an application, not to run the core                                                     | Node 24 or later                                                                               |
| Bun                 | the Node addon                                                | macOS 15 or later on Apple silicon                                                                                        | no Bun version is declared                                                                     |
| React Native        | `-react-native` (XCFramework, four Android ABIs, TurboModule) | iOS 18.0 or later on arm64 devices and the arm64 simulator; Android API 31 or later (arm64-v8a, armeabi-v7a, x86, x86_64) | React Native 0.81 or later, the New Architecture, a development or release build (not Expo Go) |
| Swift (iOS)         | the `ConvexEmbedded` release tree, a binary XCFramework       | iOS 18.0 or later on arm64 devices and the arm64 simulator                                                                | Swift 5.10 tools                                                                               |
| Kotlin (Android)    | `sh.estifanos.convex.embedded:android` and its Gradle plugin  | Android API 31 or later (arm64-v8a, armeabi-v7a, x86, x86_64)                                                             | Java 17; the plugin builds against Android Gradle plugin 9.5.3                                 |

The Swift package in a checkout is not consumable: it names a local XCFramework build. Only the
release tree (`node tools/build.ts mobile ios --release <version> <dir>`) names the XCFramework by
URL and checksum.

## Not shipped

- Windows, macOS on Intel, Linux on arm64 and musl have no addon: the Node and Bun clients fail
  to load the core there, unless `CONVEX_EMBEDDED_NATIVE` names a source-built addon.
- The iOS simulator slice is arm64 only, so an Intel Mac, or a build that also builds x86_64 for the
  simulator, cannot link the core.
- The Rust crates are not published; they ship as the built artifacts above.

## Building from source

A checkout builds with the nightly toolchain `rust-toolchain.toml` pins; `rust-version` in
`Cargo.toml` is nominal and is not a minimum a stable toolchain meets. Shipped artifacts build only
through `node tools/build.ts`, and the mobile libraries and the Node addon only on macOS on Apple
silicon (the Linux pack compiler is built in Docker).
