---
title: host
description: The native host loop every native platform drives the core through, and the C and JNI ABIs it calls that loop by.
---

`crates/host` is the loop every native platform runs its core on: iOS, Android and React Native
through its ABIs, and the bench's device gates. It owns one serial thread per open store and one
inbox (an `mpsc` channel, its sender waking the thread's one `mio` poll) every event reaches that
thread through, and one sync thread beside it that syncs the files the core asks a fence for. It
is a host crate, not a core one: it is where the threads, the channel and the one timer live, so
that the core needs none.

Each ABI is a module behind its own feature, a thin shim over `Host`: `abi::c` (`abi-c`) for Swift
and the React Native TurboModule's C++, and `abi::jni` (`abi-jni`, which takes `abi-c` with it) for
Kotlin and React Native Android's platform. Built with an ABI, the crate is the library iOS and
Android link, `convex_embedded_host` (a static library for iOS, a shared one for Android), with the
header `crates/host/include/convex_embedded_host.h`. A platform names its store by the handle its
open answered; it never enters the store, and a wait for a reply holds no lock the core needs.

The browser and Node do not use it: there the JavaScript loop
(`packages/embedded/src/storage/loop.ts`) calls the core synchronously on the thread that opened
it.

## The idea

The native platforms each have their own threads, run loops and socket APIs, and none of that
should leak into the core. The host crate is the classic event loop, reduced to what the core
needs: one serial thread per store, one inbox every event arrives through, and one timer set to
the instant the core names. It is the I/O half of the [sans-I/O](/architecture/crates/remote#the-idea) split whose protocol
half is `crates/kernel` and `crates/remote`. Backpressure on inbound frames is the socket's own: a reader
thread hands the core one frame and waits until the core takes it, so unread frames wait in the
TCP window rather than in memory.

The crate is cut by interface, not by platform: the C ABI and JNI are modules behind features of
the same crate, because what differs between iOS and Android is how they call the loop, not the
loop.

## Where it sits

- **Depends on:** `kernel`, `binding`, `storage`, `pack`, `value`, `mio`; `jni` with `abi-jni`;
  `endpoint` (with its byte-stream relay carrier), `seal` and `libc` with `endpoint`.
- **Used by:** `packages/swift` (only `Sources/ConvexMobile/Core.swift` calls the C ABI),
  `packages/kotlin` (through JNI), the React Native module in `packages/platforms/react-native`
  (`cpp/`, `ios/`, `android/`), the Node addon (`crates/node`, for the endpoint), and `bench/core`
  with `abi-c`.

## Main types

| Item                     | Role                                                                                                                                             |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| `Host`                   | a store's handle: `open`, `call`, `give`, `frame`, `chunk`, `append`, `export`, `suspend`, `resume`, `close`                                     |
| `Performer`              | what a platform implements: `perform(Turn)` for a turn's effects, `failed` for a failure                                                         |
| `Turn`                   | a turn's reply: the step, and each effect, which the platform performs or leaves for the application                                             |
| `Answer`, `Once`         | reply channels that settle exactly once, and settle as closed if dropped unsent                                                                  |
| `SyncThread`             | the store's one sync thread: syncs each fence the core hands it, then wakes the store's thread (`kernel::Syncer`); the Node addon starts one too |
| `Holds`                  | the native client's hold on a turn's answers while a mutation it made is untaken, and the subscribers it lands them on                           |
| `Clock`                  | samples the monotonic and wall clocks into `value::Time`, and draws the 32 bytes of entropy at open                                              |
| `delete`, `place`, `map` | removing a store's files; placing a pack (one at a time per process), each file verified as copied; reading a pack where the build put it        |

## The ABIs

| Entry point                                                                                                                  | Role                                                                                                               |
| ---------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| `cem_admit`                                                                                                                  | admits the library for the platform's contracts                                                                    |
| `cem_open_path`                                                                                                              | opens a store under its key with the platform's performer table                                                    |
| `cem_store_slot`                                                                                                             | the name of the slot the store's key lives in, read or filled before the open                                      |
| `cem_call`, `cem_give`, `cem_frame`, `cem_network`                                                                           | a call answered at once; inputs for a turn, numbered; a socket's frame; the network's state                        |
| `cem_dial`                                                                                                                   | the deployment's sync URL and header                                                                               |
| `cem_suspend`, `cem_resume`                                                                                                  | letting the store's lease go at the process's suspension, and taking it again                                      |
| `cem_transfer_chunk`, `cem_transfer_append`, `cem_export_file`                                                               | file bytes, a chunk at a time                                                                                      |
| `cem_map`, `cem_place`, `cem_delete_path`, `cem_close`                                                                       | mapping or placing a pack; deleting a store; closing                                                               |
| `cem_value_walk`                                                                                                             | walks one value (`binding::values`) into a sink                                                                    |
| `cem_json_read`, `cem_buffer_free`                                                                                           | Convex JSON into the value encoding; freeing a returned buffer                                                     |
| `cem_hold_open`, `cem_hold_close`, `cem_hold_make`, `cem_hold_unmake`, `cem_hold_land`, `cem_hold_release`, `cem_hold_clear` | a client's hold on the answers of a turn that has not taken its mutation (`docs/spec/queries/watches.yaml`, Taken) |
| `cem_failure`                                                                                                                | a failure's code and text as a returned buffer                                                                     |
| `cem_tally`, `cem_gate`                                                                                                      | the diagnostics build's counters of the crossings into the core, and its gate on socket frames                     |
| `CemPerformer`                                                                                                               | the performer table: `perform`, `app` and `release`                                                                |
| `Java_dev_convex_embedded_host_Native_*`                                                                                     | the JNI entry points                                                                                               |
| `cem_android_*`                                                                                                              | the React Native Android platform bridge                                                                           |

Every platform admits the library before it opens a store: it hands `cem_admit` (or JNI's
`Native.admit`) the bridge, wire and storage contracts it was generated with, and the ABI refuses a
mismatch `EMBEDDED_RUNTIME`, the one code every host answers it with (`docs/spec/sync/contracts.yaml`, Admit).

- **Swift.** `Core.open` builds a `CemPerformer` whose `perform` and `app` forward each reply to
  the device's serial queue, which decodes the effects (generated `Wire.swift`), performs sockets
  (`URLSessionWebSocketTask`), transfers and auth, and gives every completion back as an encoded
  input through `cem_give`. The public API copies the Convex Swift SDK's.
- **Kotlin.** The core hands Kotlin the whole turn's reply as one buffer; Kotlin decodes the
  effects (generated `Wire.kt`) and answers with encoded inputs. Sockets are OkHttp. The public API
  copies the Convex Android SDK's.
- **React Native.** A C++ TurboModule over the C ABI hands the effects `perform` hands it to the
  native library's own performer (the Swift and Kotlin libraries' `Platform`, compiled into the
  module), which performs them as it does the library's stores', and hands `app`'s reply to
  JavaScript, which answers auth and delivers publications.

Every host reads and writes the one encoding the core does: there is no per-effect C struct. A
call or watch is given with number 0 and `cem_give` (JNI's `Native.give`) answers the number the
core assigned it, so no host keeps a counter. `cem_frame` answers the core's reason when a frame
will never be read. The C header (from cbindgen, which the build script writes only with `abi-c`)
is written by `node tools/generate.ts`; `--check` refuses drift. The `host` contract identity digests this crate's surface, its ABIs included, so changing
a signature rotates it (`docs/spec/sync/contracts.yaml`, Derived).

## The loop

Each pass of the runner takes the first event (or wakes at the core's instant), then drains the
rest already queued. It answers each call among them at once through `Core::call`, hands the
inputs among them to one `Core::run`, and passes the effects the turn released to the platform's
`Performer`. The loop keeps two effects for itself: a socket frame taken (which releases the
reader blocked handing it over) and its own close. A `Busy` core goes round again at once; an idle
one waits in one `mio` poll, which the inbox's waker ends, or until the instant its earliest clock
names, the thread's one timer. The endpoint's sockets register with that same poll.

A frame's reader blocks in `Host::frame` until the core has taken that frame, so frames never pile
up in memory faster than the driver consumes them; when nothing reads, the core lets them go.

A fence the core asks (`docs/spec/storage/durability.md`, Asked) leaves the store's thread as its
turn ends: `SyncThread` syncs the file, leaves the completion for the core's next run and wakes
the thread through its inbox's waker, so the thread never waits on a disk
(`docs/spec/runtime/host.yaml`, Synced).

The iOS and Android libraries install `value::region::Regions` as their global allocator (set by
`tools/build.ts` on the library alone), so a core turn's blocks come from a region its end returns
to the system (`docs/spec/storage/arenas.md`, Regions).

A store is named by the number its open answered, which is never reused. Once its thread has
closed the store, its inbox is let go, so a completion that outlives the store (a socket reader, a
late transfer) is refused as closed rather than reaching another store.

## The endpoint

`endpoint` (the feature both ABIs and the Node addon enable) runs the sans-I/O endpoint of
`crates/endpoint` on the loop: `net.rs` holds the UDP socket and the relay's TCP socket on the
loop's poll, and the endpoint carries the relay's WebSocket over that byte stream itself, with TLS
through rustls for `https`. QUIC's loss and probe deadline is the loop's one timer. `station.rs`
serves the endpoint and the local network's DNS-SD on one poll, which the native loop and the Node
addon's endpoint thread each hold: mDNSResponder's `dns_sd` on Apple (`discovery.rs`), the crate's
own Multicast DNS on Linux (`mdns.rs`, `responder.rs`), and on Android the platform's `NsdManager`,
handed what to advertise and browse. The loop performs the session's `listen`, `dial`,
`transmit`, `unlink` and `browse` itself (`peer.rs`) and hands the core what the station reports.

A socket's read buffer is sized by what its peer may send: the UDP socket's one datagram of the
`max_udp_payload_size` the endpoint advertises free before each read, in one buffer that makes
room for the most one turn has read and that `bytes` reclaims in place once a turn's datagrams
are dropped; the relay's one largest relay message (a frame type and iroh-relay's 64 KiB
`MAX_PACKET_SIZE`). A relay socket that reached the relay and closes is dialed again after
Convex's reconnect backoff (`endpoint::Backoff`, doubled for each socket in a row the relay closed
before serving it a frame), which a network change ends; one whose interface a network change
removed is let go and dialed again at once. A relayed peer's mapped address is released with the
last connection holding it. A dial resumed with 0-RTT opens its stream before
the handshake; if the peer rejects the 0-RTT, the stream is opened again, or the link ends `Lost`
when bytes had already gone into it.

## Invariants

- **Every wait ends on its event**: the loop waits on its inbox or the core's wake and never
  polls; it checks its inbox before every continuation (`docs/spec/principles.yaml`, Events).
- **Inbound frames are bounded by the driver taking them** (`docs/spec/sync/frames.yaml`).
- **Time and entropy enter here**, never in the core (`docs/engineering/shape.yaml`, Time, Entropy).
- **Placing a pack is single-flight and verifies each file once** (`docs/spec/runtime/pack/manifest.yaml`, Verified).
- **A panic ends the pass** it happened in, and the store answers `EMBEDDED_INVARIANT` from then on.
- **A wait that fails ends the thread**: the store fails `EMBEDDED_INVARIANT` with the poll's
  cause, a close it was serving answers that failure, and its inbox goes, so every later event
  answers closed.
- **The performer table splits each turn in two**: the effects the platform performs
  (`BINDING_DECLARATION.performer`) to `perform`, the rest to `app`, each in the turn's order
  (`docs/spec/principles.yaml`, Events).
- **Each ABI settle callback fires exactly once**, on any thread, even when its call is dropped;
  no panic or exception crosses an ABI.

## Where the cost lives

- An event is one lookup of its store's inbox, O(log open stores), and a copy of its bytes.
- A turn's reply is walked once and compacted in place as the platform takes its effects.
- A file is read a chunk per round trip to the core's thread, reusing one buffer.
- The bench's `scale host` gate (`bench/core`) counts the loop's allocations at n and 10n effects.
- Every ABI entry point copies its input bytes once into the core's queue; the performer decodes
  only the effects the loop answers itself, and copies the platform's effects once into their own
  reply, the rest compacted in place.
- JNI chunk reads reuse the caller's direct buffer when it fits.

## Further reading

- [remote](/architecture/crates/remote#the-idea): the sans-I/O split between the core and this loop.
- The platform pages: [iOS](/platform/ios), [Android](/platform/android),
  [React Native](/platform/native).
- [Influences](/architecture/influences).
