cmake_minimum_required(VERSION 3.22.1)

project(convex_embedded_rows LANGUAGES CXX)

# The row builder Hermes runs a page through (`src/expo/decoder.ts`), the C++ the iOS module
# compiles too, over the mobile library's walk (`cem_rows_walk`) and React Native's JSI.
add_library(convex_embedded_rows SHARED
  ../cpp/ConvexEmbeddedRows.cpp
  src/main/cpp/ConvexEmbeddedRowsJni.cpp
)

set_target_properties(convex_embedded_rows PROPERTIES
  CXX_STANDARD 20
  CXX_STANDARD_REQUIRED ON
  CXX_EXTENSIONS OFF
)

# The library cargo builds carries no SONAME, so it is linked by name, not by the path it was
# found at, and the app's loader finds it beside this one.
add_library(convex_embedded_mobile SHARED IMPORTED)
set_target_properties(convex_embedded_mobile PROPERTIES
  IMPORTED_LOCATION ${CMAKE_CURRENT_SOURCE_DIR}/../native/android/${ANDROID_ABI}/libconvex_embedded_mobile.so
  IMPORTED_NO_SONAME TRUE
)

target_include_directories(convex_embedded_rows PRIVATE
  ../cpp
  ../native/android/include
)

find_package(ReactAndroid REQUIRED CONFIG)

target_link_libraries(convex_embedded_rows
  ReactAndroid::jsi
  convex_embedded_mobile
)
