require "json"

unless defined?(install_modules_dependencies)
  # `install_modules_dependencies` is defined in react_native_pods.rb, which `pod ipc spec` does
  # not load.
  react_native = File.dirname(`node --print "require.resolve('react-native/package.json')"`)
  require File.join(react_native, "scripts/react_native_pods")
end

package = JSON.parse(File.read(File.join(__dir__, "package.json")))

Pod::Spec.new do |s|
  s.name = "ConvexEmbeddedNative"
  s.version = package["version"]
  s.summary = package["description"]
  s.description = package["description"]
  # LICENSES holds the Apache License, NOTICE and the notices for QuickJS-ng, ICU and the Rust crates
  # linked into the XCFramework; `node tools/build.ts version` writes it for a release, as it writes
  # every package's license files, so a checkout names the license by its type alone.
  licenses = File.exist?(File.join(__dir__, "LICENSES"))
  s.license = licenses ? { :type => package["license"], :file => "LICENSES" } : package["license"]
  s.author = package["author"]
  s.homepage = package["homepage"]
  s.source = { :git => package["repository"]["url"].delete_prefix("git+"), :tag => s.version.to_s }
  s.platforms = { :ios => "18.0" }
  s.swift_version = "5.9"
  s.static_framework = true

  s.frameworks = "CoreFoundation", "Network", "Security", "UIKit"
  s.libraries = "iconv", "c++"
  # `node tools/build.ts mobile ios` places the Swift library's sources
  # (`packages/swift/Sources/ConvexEmbedded`) beside the XCFramework, whose `Platform` performs each
  # store's effects as it does the library's own stores'.
  s.source_files = "ios/**/*.{h,m,mm,swift}", "native/apple/ConvexEmbedded/**/*.swift", "cpp/**/*.{h,hpp,cpp}"
  # C++ and Objective-C++ headers, kept out of the module Swift imports.
  s.private_header_files = "cpp/**/*.{h,hpp}", "ios/**/*.h"
  # Convex's ICU data (`node tools/build.ts icu`), which the core places from the application
  # bundle into the app's support files once.
  s.resources = "icu/icu.dat"
  s.vendored_frameworks = "native/apple/ConvexEmbedded.xcframework"
  # The xcframework's only simulator slice is arm64, so a simulator build that also builds
  # x86_64 (a Release build builds every architecture) has no module to compile against.
  pod_settings = {
    "DEFINES_MODULE" => "YES",
    "SWIFT_COMPILATION_MODE" => "wholemodule",
    "CLANG_CXX_LANGUAGE_STANDARD" => "c++20",
    "EXCLUDED_ARCHS[sdk=iphonesimulator*]" => "x86_64"
  }
  # `packages/embedded/bench/native/diagnose.ts` installs the pods with
  # CONVEX_EMBEDDED_DIAGNOSTICS=1, compiling in the memory read; every other build leaves it out.
  if ENV["CONVEX_EMBEDDED_DIAGNOSTICS"] == "1"
    pod_settings["SWIFT_ACTIVE_COMPILATION_CONDITIONS"] = "$(inherited) CONVEX_EMBEDDED_DIAGNOSTICS"
    pod_settings["GCC_PREPROCESSOR_DEFINITIONS"] = "$(inherited) CONVEX_EMBEDDED_DIAGNOSTICS=1"
  end
  s.pod_target_xcconfig = pod_settings
  s.user_target_xcconfig = {
    "EXCLUDED_ARCHS[sdk=iphonesimulator*]" => "x86_64"
  }
  # The TurboModule headers and the codegen's spec (`specs/NativeConvexEmbedded.ts`) the C++ module
  # (`cpp/`, shared with Android) compiles against.
  install_modules_dependencies(s)
end
