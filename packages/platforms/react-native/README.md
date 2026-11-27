# @estifanos-sh/convex-embedded-react-native

The React Native module of [`@estifanos-sh/convex-embedded`](https://github.com/estifanos-sh/convex-embedded): the iOS XCFramework, the Android libraries, the TurboModule and the podspec. A React Native app adds it beside the main package at the same version, since autolinking sees only an app's direct dependencies; the app imports `@estifanos-sh/convex-embedded/native`, never this package.
