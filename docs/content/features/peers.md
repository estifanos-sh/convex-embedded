---
title: Peers
description: A session shares each write with the signed-in user's other devices as it lands, over the local network or a relay, while the deployment still decides every write.
---

A session links this device to the signed-in user's other devices. While it is open, each write
the device makes reaches the devices it links to as it lands, before the deployment answers, and
theirs reach it. Two devices on one network keep working together with the deployment out of
reach; once either reaches the deployment, every write is pushed and decided there as before.

```ts
import { Session } from "@estifanos-sh/convex-embedded/peer";

const session = await Session.open(client);
const stop = session.subscribeToState((state) => {
  if (state.kind === "open" && state.refused !== null) {
    console.warn(`a peer link was refused: ${state.refused}`);
  }
});

stop();
await session.close();
```

`Session.open(client)` resolves once the device's core holds the session; it waits on no peer,
network or sign-in. `state()` reads where the session stands and `subscribeToState(fn)` hears each
change: `{ kind: "open", links, refused }`, with the number of links whose handshake completed and
the `PeerRefusal` of the latest refused link (`null` once a link opens), or `{ kind: "closed" }`
after `close()`. Every client opens one the same way: `Session` from `/peer` on the browser, Node,
Bun and React Native, `Session.open(_:)` in Swift and `Session.open(client)` in Kotlin
([iOS](/platform/ios), [Android](/platform/android)).

## What a session shares

A session shares effects, never calls. The device that makes a write runs its mutation once, as
it does offline, and sends its peers the rows and collaborative field changes the run wrote, with
the plain values of only the fields it changed. No other device runs the handler, and every query
stays a run over each device's own store, so a peer's write shows in your queries as it lands.

- **The deployment still decides.** A peer's write is advisory until the deployment answers it:
  the deployment runs each write's mutation as it runs any device's
  ([Functions](/guide/functions#replicated-mutations)), and a peer whose write it refuses or
  decides otherwise sees the deployment's answer once it lands. A receiving device checks no
  authorization; the author's device and the deployment do.
- **No write is lost.** Each device pushes its own writes. A device that cannot reach the
  deployment hands its unsent writes to a linked peer that can, which pushes them as that device's
  and gives back what it has not pushed when their link ends; with every device online, nothing
  crosses this way and a session costs the deployment nothing extra.
- **Peers see what writes wrote.** A peer sees the rows and fields another device's runs wrote,
  never their arguments or identity claims. [Sealed fields](/features/sealed-fields) travel as the
  envelopes the author's store holds and open on a peer only under the keys it holds, as the
  deployment's copy does; the keyring records a peer needs travel over the link too.
- **Closing drops what is not settled.** The last `close()` of a device's sessions drops every
  write of another device that the deployment has not answered, leaving the store as the
  deployment last answered it; this device's own writes are untouched. A peer that vanishes
  without closing leaves its writes in place until they settle.

## Who links

A session's members are the devices of the user signed in on this one, as the deployment's
directory lists them: each device writes its own row, signed by the device's key, once it is
signed in. A device signed in as another user, a signed-out device and a removed one link to
nobody. Removing a device from the account (`keys.remove`, [Your device's
keys](/features/sealed-fields#your-devices-keys)) removes it from every session as well.

Two devices link only when they run the same wire contract and the same schema. A link refused is
`EMBEDDED_PEER_REFUSED`, its reason the session's `refused`: `contract` (another wire contract),
`schema` (another schema), `identity` (a key the directory does not list for this user) or `limit`
(a frame past a bound). Both devices keep their writes, and each reaches the deployment on its own.

## Finding peers

A device finds its peers on the local network by DNS-SD (Bonjour), advertising the service
`_convex-embedded._udp`, and reaches the rest through a relay. Each link is a QUIC connection
whose TLS handshake proves the peer's key, so a wrong address costs a failed path, never trust.

Relays are the deployment's setting: its `CONVEX_EMBEDDED_RELAYS` environment variable lists them,
comma-separated http or https URLs, and its directory hands them to every device, so changing them
needs no deploy and no new build:

```sh
npx convex env set CONVEX_EMBEDDED_RELAYS https://relay.example
```

With it unset, a session links over the local network only. An entry that is not an http or https
URL is refused `EMBEDDED_DEFINITION`.

| Host                    | Local network                                                                          | Relay                        |
| ----------------------- | -------------------------------------------------------------------------------------- | ---------------------------- |
| Browser                 | none: a page has no UDP                                                                | every link, over a WebSocket |
| Node, Bun               | Bonjour on macOS; the addon's own Multicast DNS on Linux                               | yes                          |
| iOS, React Native (iOS) | Bonjour; the app's `Info.plist` declares the service ([iOS](/platform/ios))            | yes                          |
| Android (Kotlin)        | `NsdManager`; below API 34 a device advertises but does not browse, and dials by relay | yes                          |
| React Native (Android)  | none yet                                                                               | every link                   |

## Further reading

- [Guarantees](/features/guarantees), what a write means after a crash, a power cut or a refusal.
- [Errors](/reference/errors), `EMBEDDED_PEER_REFUSED` and the other codes.
- [The endpoint crate](/architecture/crates/endpoint), the peer endpoint behind every host.
