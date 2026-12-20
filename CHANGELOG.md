# Changelog

Every package of a release has one version (the npm packages, the Android library and Gradle
plugin, the Swift package); see the [support matrix](docs/content/reference/support.md). Until 1.0
any release may change the API. [Entrypoints outside semver](docs/content/reference/exports.md#outside-semver)
may change in any release.

Releases up to 0.0.19 are not recorded here.

## Unreleased

### Changed

- The license is the Apache License 2.0, Copyright Estifanos, LLC (`LICENSE`, `NOTICE`). Versions
  published before this release stay under the MIT license they shipped with.
- **Android:** the library and the Gradle plugin move from `dev.convex.android` and
  `dev.convex.embedded` to `sh.estifanos.convex.embedded`: the Kotlin package, the Maven group, the
  plugin id and the React Native module's package. Replace `dev.convex.android.*` and
  `dev.convex.embedded.*` imports, `dev.convex:android` and `id("dev.convex.embedded")`.
- **iOS:** the Swift module and product `ConvexMobile` are now `ConvexEmbedded`, so an app can link
  convex-swift as well. Replace `import ConvexMobile` with `import ConvexEmbedded`.
- **Minimum versions rise:** iOS 18.0 (the Swift package, the React Native pod and the iOS
  libraries; the package said 15 and the podspec 15.1), Android API 31 (the Kotlin library, the
  React Native module and the libraries' NDK platform; the library said 26, the other two 24), macOS 15 for the
  Node addon and the pack compiler, and Node 24 for the package and the build plugins (it said
  22.12). An app below a floor fails to install, merge its manifest or resolve the package.

### Added

- Every package and release carries `LICENSE`, `NOTICE` and `THIRD_PARTY_NOTICES` (QuickJS-ng, ICU,
  wasi-libc, libc++, and the Rust crates and bundled JavaScript each includes), however it is
  packed: a platform package's `prepack` writes them. The React Native package also carries them
  as `LICENSES`, which its podspec names as the pod's license.
- Each file derived from the Convex Swift and Android SDKs begins with a notice of how it was
  changed, and `NOTICE` lists them.
- The Android library and Gradle plugin publish to Maven Central as `sh.estifanos.convex.embedded`
  (library artifact `android`) at the npm version.
- `node tools/build.ts publish` releases the packages in lockstep; `pnpm publish` by hand stops.
- `SECURITY.md`, this changelog and the [support matrix](docs/content/reference/support.md).

### Removed

- `FakeFfiClient` no longer ships in the Android library; it is a test source.
