---
title: mobile
description: The C ABI and JNI that the iOS and Android libraries and the React Native module call the core through.
---

`crates/mobile` is the library iOS and Android link (`convex_embedded_mobile`, built as a static
library and a shared library). It is a set of thin shims over `crates/host`: a C ABI for Swift and
for the React Native TurboModule's C++, and JNI for Kotlin. A platform names its store by the
handle its open answered; it never enters the store, and a wait for a reply holds no lock the core
needs.

## Where it sits

- **Depends on:** `host`, `binding`, `storage`, `pack`, `value`; `jni` on Android.
- **Used by:** `packages/swift` (only `Sources/ConvexMobile/Core.swift` calls the C ABI),
  `packages/kotlin` (through JNI), and the React Native module in `packages/embedded`
  (`cpp/`, `ios/`, `android/`); `bench` for its device gates.

## Main entry points

| Entry point                                                       | Role                                                         |
| ----------------------------------------------------------------- | ------------------------------------------------------------ |
| `cem_open_path`                                                   | opens a store with the platform's performer table            |
| `cem_call`, `cem_give`, `cem_frame`                               | a call answered at once; inputs for a turn; a socket's frame |
| `cem_transfer_chunk`, `cem_transfer_append`, `cem_export_file`    | file bytes, a chunk at a time                                |
| `cem_place`, `cem_delete_path`, `cem_close`                       | placing a pack; deleting a store; closing                    |
| `cem_rows_walk`                                                   | walks a page's rows into a sink without building values      |
| `cem_*_contract_id`                                               | the bridge, wire and storage binding identities              |
| `CemPerformer` and `cem_connected`, `cem_closed`, `cem_uploaded`… | the generated performer table and per-input completions      |
| `Java_dev_convex_embedded_mobile_Native_*`                        | the JNI entry points                                         |
| `cem_android_*`                                                   | the React Native Android platform bridge                     |

## How each platform performs effects

- **Swift.** `Core.open` builds a `CemPerformer` whose callbacks forward to the device's serial
  queue, which performs sockets (`URLSessionWebSocketTask`), transfers and auth, and gives every
  completion back as an encoded input through `cem_give`. The public API copies the Convex Swift
  SDK's.
- **Kotlin.** The core hands Kotlin the whole turn's reply as one buffer; Kotlin decodes the
  effects (generated `Wire.kt`) and answers with encoded inputs. Sockets are OkHttp. The public API
  copies the Convex Android SDK's.
- **React Native.** A C++ TurboModule over the C ABI performs sockets and transfers through a
  platform object (`URLSession` on iOS, OkHttp on Android) and hands the rest of each reply to
  JavaScript, which answers auth and delivers publications.

## Generated code

`crates/mobile/src/performer.rs` (the performer table and the completions) and
`crates/mobile/include/convex_embedded_mobile.h` (the C header, from cbindgen) are written by
`node scripts/generate.ts` from the binding declaration's `performer` section; `--check` refuses
drift. The mobile contract identity digests this crate's and `host`'s surfaces, so changing a
signature rotates it (Contracts).

## Invariants

- **The performer table has one function per platform-performed effect**, with the rest of the
  reply going to the application (Shape).
- **Each settle callback fires exactly once**, on any thread, even when its call is dropped.
- **Placing a pack streams and verifies each file once**; Android reads compressed assets through
  the NDK (Engine, "Pack").

## Where the cost lives

- Every entry point copies its input bytes once into the core's queue.
- The performer borrows each effect's fields as slices; it copies nothing but a fetch's headers.
- `cem_rows_walk` reads rows in place: its allocations scale with the page, not the rows.
- JNI chunk reads reuse the caller's direct buffer when it fits.
