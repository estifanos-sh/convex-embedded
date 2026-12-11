---
name: cpp-patterns
description: Convex Embedded's C++ and Objective-C++ conventions from the React Native module -- every boundary (extern "C", JSI host function, C callback handed to Rust, Objective-C block) lets no exception cross it, the module's typed failure text as the error channel, ownership across the FFI as a smart pointer released once, no JNI in C++ (the library's Rust JNI reaches Java), lengths from outside checked before they narrow, no threads or timers beyond the host rules, comments per CLAUDE.md, the naming of packages/platforms/react-native/cpp, and ICU4C and QuickJS never hand-edited -- and where these override the generic cpp-coding-standards skill. Use whenever you write, edit or review C++ or Objective-C++ in packages/platforms/react-native/cpp, packages/platforms/react-native/ios or packages/platforms/react-native/android.
---

# C++ patterns

The hand-written C++ is the React Native module (`packages/platforms/react-native/cpp`, `ios`,
`android/src/main/cpp`): the pure C++ TurboModule over the host library's C ABI, with exceptions and
C++20 (`packages/platforms/react-native/android/CMakeLists.txt`). ICU4C is called from Rust through its C API
(`crates/icu`), with no C++ of ours beside it. The module is a thin end: the core is Rust and sans-IO
(AGENTS.md, Principle 3), so C++ performs what a platform must and holds no policy. No C++ calls
JNI: Android's platform reaches the Kotlin platform through the library's `cem_android_*`, whose
Rust (`crates/host/src/abi/jni/android.rs`, `crates/host/src/abi/jni/mod.rs`) is the one JNI surface.

Load `cpp-coding-standards` for idiom. Where it disagrees with this page, this page wins.

## Where this overrides `cpp-coding-standards`

| `cpp-coding-standards` says                                          | Here                                                                                                                                                                                        |
| -------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| E.2, E.14: throw custom exception types to signal failure            | Only inside the module, between its own C++ functions (`Platform` methods throw `std::runtime_error`). Nothing throws across a boundary                                                       |
| E.17: do not catch every exception in every function                 | A boundary function catches everything it can raise, or is `noexcept` so a failure ends the process rather than unwinding into Rust, Java, Swift or the JavaScript engine                    |
| Concurrency (CP.\*): `std::thread`, `std::async`, `std::condition_variable` | None. The library owns its serial thread; the platform answers from whichever thread finished its work; a wait ends on its event (Principle 3). A `std::mutex` guards state two threads reach |
| Example comments, Doxygen blocks on every function                   | CLAUDE.md: no narration; a comment says what the code cannot. The upstream examples' comments are not a style to copy                                                                       |
| `std::format`, `std::span`, concepts, ranges (C++20/23)              | The module is C++20. Use what the file's standard has, and add nothing that grows a shipped artifact (`docs/engineering/size.yaml`)                                                              |
| Naming per the guidelines' examples                                  | The names already in the file and its neighbours (below)                                                                                                                                    |

## 1. No exception crosses a boundary

A boundary is every function something other than our C++ calls or that we hand to something else:
the C function pointers in `CemRowSink`, `CemSettle`, `CemOpened` and `CemAndroidSettled` the Rust
library calls back, Objective-C blocks Swift calls, and the host functions a TurboModule hands JSI.
An exception unwinding through Rust or Swift is
undefined behaviour.

The module's error channel is the failure text a `Settle` rejects with, or an empty string for success. Inside
the module, `Platform` methods throw `std::runtime_error` and the TurboModule methods catch it where
they settle a promise (`NativeConvexEmbedded::open`):

```cpp
try {
  std::string resolved = platform_->resolve(path);
  cem_open_path(resolved.c_str(), selectorKey.c_str(), defaultIdentityKey.c_str(), ..., opened);
} catch (const std::exception &error) {
  settle.reject(error.what());
}
```

A callback the library invokes is `noexcept`. Where its body can throw (the JSI calls in the row
sink's callbacks, a `std::function` the platform supplied), it catches, keeps the `std::exception_ptr`
and ignores the rest of the walk, and the caller rethrows once control is back in C++
(`Builder::guard` in `packages/platforms/react-native/cpp/ConvexEmbeddedRows.cpp`).

## 2. Ownership across the FFI

A raw `new` appears nowhere. Ownership that crosses to C is `std::make_unique<T>(...).release()` on
the way out and `std::unique_ptr<T>` taken back at the one place that frees it
(`settled` in `android/src/main/cpp/ConvexEmbeddedAndroidPlatform.cpp`, `answered`, `opened`): each callback context is freed
exactly once, by the callback that receives it. A buffer the library hands over (`CemBuffer`) is freed
by `cem_buffer_free` through an owner (`Reply`, `Buffer`), never by hand on each path. The one leak by
design is `~NativeConvexEmbedded` (`docs/spec/runtime/native.yaml`, Leaked).

A buffer borrowed from the runtime (`ArrayBuffer::data`) or lent by the library (`CemSlice`) is not
kept past the call that borrowed it.

## 3. Lengths from outside

A length, offset or count from JavaScript or Rust is checked in its own type before it narrows or
indexes: a JavaScript number is in range before it is a `size_t` or an `offset + at`, and a size is
not cast to `uint64_t` before its sign is known. Initialize every local that a call may leave
unwritten on failure (`double values[2] = {0, 0}`).

## 4. Threads and time

No `std::thread`, `std::async`, sleep, timer, `std::chrono` deadline or polling loop (AGENTS.md,
Principle 3; the time rule is enforced for Rust and TypeScript, and holds here too). The platform
code is the host's IO end: it starts a socket or a transfer and calls its `Done` or `Answer` exactly
once, when the platform reports the end.

## 5. Comments

A comment in this code is a citation of the spec rule the code keeps, in the file's `///` style
(`/// docs/spec/runtime/native.yaml, Owned`); `docs/spec/runtime/native.yaml` states the module's
constraints, invariants and reasons, and `tools/citations.ts` holds each area's prose to 0. A
behaviour no rule states gets a rule in the same change, never a prose comment. A namespace's
closing `// namespace x` is a marker, not prose.

## 6. Naming and shape of the existing C++

- `packages/platforms/react-native/cpp`, `ios`, `android/src/main/cpp`: Google style, two-space indent,
  `namespace convex_embedded` (the TurboModule in `facebook::react`), `lowerCamel` functions and
  members, trailing underscore on a data member, `ConvexEmbedded*` file names, `///` comments. The
  platform is a class (`Platform`) with a `static open`, never a free factory; each host implements it
  (`ApplePlatform`, `AndroidPlatform`) and answers through `Done` and `Answer<T>`.
- A C name from the host library is `cem_*` and `Cem*`, generated into
  `crates/host/include/convex_embedded_host.h` by `node tools/generate.ts`; fix the generator,
  never the header.

## 7. Fetched sources

ICU4C and QuickJS are releases, not our code, and neither is held to this page's rules. Neither is
in the tree: `tools/sources.ts` fetches each by its digest into `target/sources`, and
`crates/icu/icu4c` and `crates/runtime/quickjs` hold its `convex-embedded.patch` and license. A change to either goes in the patch file, and only
where no API of theirs gives the behaviour; a port of an upstream commit is a patch file of its own
beside it, applied after it in the order `tools/sources.ts` lists, and QuickJS's JSON fast paths
and number digits are `json.patch`, applied after them; `interpreter.patch`, which keeps the
interpreter loop's cold helpers out of line (`docs/engineering/size.yaml`, Compiles), follows them,
and `lazy-atoms.patch`, which interns a pack's atom the first time it is named, is applied last.
