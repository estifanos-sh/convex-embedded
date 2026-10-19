// Autolinking for the pure C++ TurboModule on Android (`cpp/NativeConvexEmbedded.h`); iOS links
// through the codegen's `modulesProvider` (`package.json`).
export default {
  dependency: {
    platforms: {
      android: {
        cxxModuleCMakeListsModuleName: "convex_embedded_module",
        cxxModuleCMakeListsPath: "CMakeLists.txt",
        cxxModuleHeaderName: "NativeConvexEmbedded",
      },
    },
  },
};
