---
title: host
description: The native host loop, the serial thread and inbox every native platform drives the core through.
---

`crates/host` is the loop every native platform runs its core on: iOS and Android through
`crates/mobile`, and the bench's device gates. It owns one serial thread per open store and one
inbox (an `mpsc` channel) every event reaches that thread through. It is a host crate, not a core
one: it is where the thread, the channel and the one timer live, so that the core needs none.

The browser and Node do not use it: there the JavaScript loop
(`packages/embedded/src/storage/loop.ts`) calls the core synchronously on the thread that opened
it.

## Where it sits

- **Depends on:** `kernel`, `binding`, `storage`, `pack`.
- **Used by:** `mobile`, and `bench` under its `device` feature.

## Main types

| Item              | Role                                                                                                 |
| ----------------- | ---------------------------------------------------------------------------------------------------- |
| `Host`            | a store's handle: `open`, `call`, `give`, `frame`, `chunk`, `append`, `export`, `close`              |
| `Performer`       | what a platform implements: `perform(Turn)` for a turn's effects, `failed` for a failure             |
| `Turn`            | a turn's reply: the step, and each effect, which the platform performs or leaves for the application |
| `Answer`, `Once`  | reply channels that settle exactly once, and settle as closed if dropped unsent                      |
| `Clock`           | samples the monotonic and wall clocks into `value::Time`, and draws the 32 bytes of entropy at open  |
| `delete`, `place` | removing a store's files; placing a pack (one at a time per process), each file verified as copied   |

## The loop

Each pass of the runner takes the first event (or wakes at the core's instant), then drains the
rest already queued. It answers each call among them at once through `Core::call`, hands the
inputs among them to one `Core::run`, and passes the effects the turn released to the platform's
`Performer`. The loop keeps two effects for itself: a socket frame taken (which releases the
reader blocked handing it over) and its own close. A `Busy` core goes round again at once; an idle
one waits on the inbox, or until the instant its earliest clock names, the thread's one timer.

A frame's reader blocks in `Host::frame` until the core has taken that frame, so frames never pile
up in memory faster than the driver consumes them; when nothing reads, the core lets them go.

A store is named by the number its open answered, which is never reused. Once its thread has
closed the store, its inbox is let go, so a completion that outlives the store (a socket reader, a
late transfer) is refused as closed rather than reaching another store.

## Invariants

- **Every wait ends on its event**: the loop waits on its inbox or the core's wake and never
  polls; it checks its inbox before every continuation (Shape, `docs/laws/shape.md`; Settlement and
  durability).
- **Inbound frames are bounded by the driver taking them** (Settlement and durability).
- **Time and entropy enter here**, never in the core (Shape).
- **Placing a pack is single-flight and verifies each file once** (Engine, "Pack").
- **A panic ends the pass** it happened in, and the store answers `EMBEDDED_INVARIANT` from then on.

## Where the cost lives

- An event is one lookup of its store's inbox, O(log open stores), and a copy of its bytes.
- A turn's reply is walked once and compacted in place as the platform takes its effects.
- A file is read a chunk per round trip to the core's thread, reusing one buffer.
- The bench's `scale host` gate counts the loop's allocations at n and 10n effects.
