cmake_minimum_required(VERSION 3.22.1)

project(convex_embedded_module LANGUAGES CXX)

# The pure C++ TurboModule (`../cpp/NativeConvexEmbedded.h`) and the Android platform it calls into
# (`src/main/cpp`, over the library's `cem_android_*`, which reach the Kotlin platform), added to the application's `libappmodules.so` by autolinking
# (`../react-native.config.js`), after the codegen's `react_codegen_ConvexEmbeddedSpecs`.
add_library(convex_embedded_module OBJECT
  ../cpp/NativeConvexEmbedded.cpp
  ../cpp/ConvexEmbeddedRows.cpp
  src/main/cpp/ConvexEmbeddedAndroidPlatform.cpp
)

set_target_properties(convex_embedded_module PROPERTIES
  CXX_STANDARD 20
  CXX_STANDARD_REQUIRED ON
  CXX_EXTENSIONS OFF
)

target_compile_options(convex_embedded_module PRIVATE -fexceptions -frtti)

# `packages/embedded/bench/native/diagnose.ts` builds with CONVEX_EMBEDDED_DIAGNOSTICS=1, compiling
# in the memory read and the reconnect check's socket hold; every other build leaves them out.
if("$ENV{CONVEX_EMBEDDED_DIAGNOSTICS}" STREQUAL "1")
  target_compile_definitions(convex_embedded_module PRIVATE CONVEX_EMBEDDED_DIAGNOSTICS=1)
endif()

# The library cargo builds carries no SONAME, so it is linked by name, not by the path it was
# found at, and the app's loader finds it beside `libappmodules.so`.
add_library(convex_embedded_host SHARED IMPORTED GLOBAL)
set_target_properties(convex_embedded_host PROPERTIES
  IMPORTED_LOCATION ${CMAKE_CURRENT_SOURCE_DIR}/../native/android/${ANDROID_ABI}/libconvex_embedded_host.so
  IMPORTED_NO_SONAME TRUE
)

target_include_directories(convex_embedded_module PUBLIC
  ../cpp
  ../native/android/include
)

find_package(ReactAndroid REQUIRED CONFIG)

target_link_libraries(convex_embedded_module
  ReactAndroid::jsi
  ReactAndroid::reactnative
  react_codegen_ConvexEmbeddedSpecs
  convex_embedded_host
)
