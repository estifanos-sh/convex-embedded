---
name: cpp-patterns
description: Convex Embedded's C++, Objective-C++ and JNI C++ conventions from the real glue -- every boundary (extern "C", JNI export, JSI host function, C callback handed to Rust, Objective-C block) lets no exception cross it, the glue's UErrorCode and the module's typed failure text as the error channel, ownership across the FFI as a smart pointer released once, JNI local references scoped, lengths from outside checked before they narrow, no threads or timers beyond the host rules, comments per CLAUDE.md, the naming of crates/icu/glue and packages/embedded/cpp, and ICU4C and QuickJS never hand-edited -- and where these override the generic cpp-coding-standards skill. Use whenever you write, edit or review C++, Objective-C++ or JNI C++ in crates/icu/glue, packages/embedded/cpp, packages/embedded/ios or packages/embedded/android.
---

# C++ patterns

There are two bodies of hand-written C++. The ICU glue (`crates/icu/glue`) is the C ABI the Rust
crate `crates/icu` calls over ICU4C, built with `-fno-exceptions` and C++17 (`crates/icu/build.rs`,
`scripts/build.ts`). The React Native module (`packages/embedded/cpp`, `ios`, `android/src/main/cpp`)
is the pure C++ TurboModule over the mobile library's C ABI, with exceptions and C++20
(`packages/embedded/android/CMakeLists.txt`). Both are thin ends: the core is Rust and sans-IO
(AGENTS.md, Principle 3), so C++ performs what a platform must and holds no policy.

Load `cpp-coding-standards` for idiom. Where it disagrees with this page, this page wins.

## Where this overrides `cpp-coding-standards`

| `cpp-coding-standards` says                                          | Here                                                                                                                                                                                        |
| -------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| E.2, E.14: throw custom exception types to signal failure            | Only inside the module, between its own C++ functions (`Platform` methods throw `std::runtime_error`). Nothing throws across a boundary, and the glue has no exceptions at all                |
| E.17: do not catch every exception in every function                 | A boundary function catches everything it can raise, or is `noexcept` so a failure ends the process rather than unwinding into Rust, Java, Swift or the JavaScript engine                    |
| Concurrency (CP.\*): `std::thread`, `std::async`, `std::condition_variable` | None. The library owns its serial thread; the platform answers from whichever thread finished its work; a wait ends on its event (Principle 3). A `std::mutex` guards state two threads reach |
| Example comments, Doxygen blocks on every function                   | CLAUDE.md: no narration; a comment says what the code cannot. The upstream examples' comments are not a style to copy                                                                       |
| `std::format`, `std::span`, concepts, ranges (C++20/23)              | The glue is C++17 and compiled with the ICU sources; the module is C++20. Use what the file's standard has, and add nothing that grows the browser module (`docs/laws/size.md`)               |
| Naming per the guidelines' examples                                  | The names already in the file and its neighbours (below)                                                                                                                                    |

## 1. No exception crosses a boundary

A boundary is every function something other than our C++ calls or that we hand to something else:
`U_CDECL` functions the Rust crate calls, `JNIEXPORT` functions Java calls, the C function pointers in
`CemRowSink`, `CemSettle` and `CemOpened` the Rust library calls back, Objective-C blocks Swift calls,
and the host functions a TurboModule hands JSI. An exception unwinding through Rust, Java or Swift is
undefined behaviour.

The glue's error channel is `UErrorCode` (a function returns it, its answer travels in `IcuBytes`)
and the module's is the failure text a `Settle` rejects with, or an empty string for success. Inside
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
(`Builder::guard` in `packages/embedded/cpp/ConvexEmbeddedRows.cpp`). A JNI export catches or is
`noexcept`, and raises a Java exception with `throwState` instead of throwing.

## 2. Ownership across the FFI

A raw `new` appears nowhere. Ownership that crosses to C is `std::make_unique<T>(...).release()` on
the way out and `std::unique_ptr<T>` taken back at the one place that frees it
(`Java_dev_convex_embedded_rn_Native_settle`, `answered`, `opened`): each callback context is freed
exactly once, by the callback that receives it. A buffer the library hands over (`CemBuffer`) is freed
by `cem_buffer_free` through an owner (`Reply`, `Buffer`), never by hand on each path. The one leak by
design is `~NativeConvexEmbedded`, which comment explains.

A buffer borrowed from the runtime or the JVM (`ArrayBuffer::data`, `GetByteArrayElements`) is not kept
past the call that borrowed it, and a call that blocks (`cem_frame` waits on the driver's credit) copies
it first rather than hold a pinned array.

JNI local references: a native thread the module attached, and the JavaScript thread, run no Java
frame that frees locals when it returns, so a `Scope` holds a local frame for its lifetime and a loop
that makes one reference per element deletes each. Global references are made and deleted in one
place (`attach`).

## 3. Lengths from outside

A length, offset or count from Java, JavaScript or Rust is checked in its own type before it narrows or
indexes: `jint` is non-negative and in range before it is a `size_t` or an `offset + at`, a `jlong`
size is not cast to `uint64_t` before the sign is known, and `GetDirectBufferCapacity` covers what the
call is about to read. A refusal on a JNI path is `throwState`, on a glue path `U_ILLEGAL_ARGUMENT_ERROR`.
Initialize every local that a call may leave unwritten on failure (`jdouble values[2] = {}`).

## 4. Threads and time

No `std::thread`, `std::async`, sleep, timer, `std::chrono` deadline or polling loop (AGENTS.md,
Principle 3; the time rule is enforced for Rust and TypeScript, and holds here too). The platform
code is the host's IO end: it starts a socket or a transfer and calls its `Done` or `Answer` exactly
once, when the platform reports the end. The glue holds no state beyond the handle it hands out.

## 5. Comments

CLAUDE.md governs: no narration, no comment that restates the next line or explains a change. A
comment names a constraint, an invariant or a reason (`Frames move as the stack grows, so a frame never
points into another`). The `///` and `/** */` lines in these files say what a function answers or what
the caller must hold, in the file's own style (`///` in `packages/embedded/cpp`, `/** */` in
`crates/icu/glue`); match the density of the neighbouring code.

## 6. Naming and shape of the existing glue

- `crates/icu/glue`: one file per ICU service, `icu_<service>_<verb>` for the C ABI
  (`icu_number_open`, `icu_date_format`, `icu_list_close`), `snake_case` locals in the oldest files and
  the file's own style kept, `namespace convex` for what services share (`convex::Out`, `Spec`,
  `find`, `flatten`), an anonymous namespace for a file's helpers, `/** */` doc comments, four-space
  indent. A handle is a `struct` owning `std::unique_ptr` members, opened with `new`-free
  `make_unique(...).release()` into `void **handle`, closed by `delete static_cast<T *>(handle)`. The
  answer is an `IcuBytes` written through `convex::Out`.
- `packages/embedded/cpp`, `ios`, `android/src/main/cpp`: Google style, two-space indent,
  `namespace convex_embedded` (the TurboModule in `facebook::react`), `lowerCamel` functions and
  members, trailing underscore on a data member, `ConvexEmbedded*` file names, `///` comments. The
  platform is a class (`Platform`) with a `static open`, never a free factory; each host implements it
  (`ApplePlatform`, `AndroidPlatform`) and answers through `Done` and `Answer<T>`.
- A C name from the mobile library is `cem_*` and `Cem*`, generated into
  `crates/mobile/include/convex_embedded_mobile.h` by `node scripts/generate.ts`; fix the generator,
  never the header.

## 7. Vendored sources

`crates/icu/icu4c` (ICU4C) and `crates/script/quickjs` (QuickJS) are releases, not our code, and
neither is held to this page's rules. Neither is edited by hand: each carries a `convex-embedded.patch`
(`crates/icu/build.rs` also checks every ICU file against the release's `SHA256SUMS` with the patch
taken back out, so a hand edit fails the build). A change to either goes in the patch file; a
behaviour our glue needs from them is written in the glue first.
