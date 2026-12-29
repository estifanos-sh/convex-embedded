---
title: Peers
description: A device shares each write with the signed-in user's other devices as it lands, over the local network or a relay, while the deployment still decides every write.
---

A device links to the signed-in user's other devices once the account's keyring names it, with
nothing for the application to open. Each write the device makes reaches the devices it links to
as it lands, before the deployment answers, and theirs reach it. Two devices on one network keep
working together with the deployment out of reach; once either reaches the deployment, every write
is pushed and decided there as before.

```ts
const stop = client.subscribeToPeers((peers) => {
  if (peers?.refused != null) console.warn(`a peer link was refused: ${peers.refused}`);
});

stop();
```

`client.peers()` reads where the device's links stand and `subscribeToPeers(fn)` hears each change,
`undefined` until the core first reports: `{ links, refused, rooms }`, with the number of the
account's links whose handshake completed, the `PeerRefusal` of the latest refused link (`null`
once a link opens), and the shared spaces the device is seated in. Every client reads it the same
way: `client.peers()` on the browser, Node, Bun and React Native, `watchPeers()` in Swift and
`peersFlow` in Kotlin ([iOS](../platform/ios.md), [Android](../platform/android.md)).

## What a device shares

A device shares effects, never calls. The device that makes a write runs its mutation once, as
it does offline, and sends its peers the rows and collaborative field changes the run wrote, with
the plain values of only the fields it changed. An edit of an `e.text()` field is the exception:
peers receive it from the deployment, never over the link. No other device runs the handler, and
every query stays a run over each device's own store, so a peer's write shows in your queries as it
lands.

- **The deployment still decides.** A peer's write is advisory until the deployment answers it:
  the deployment runs each write's mutation as it runs any device's
  ([Functions](../guide/functions.md#replicated-mutations)), and a peer whose write it refuses or
  decides otherwise sees the deployment's answer once it lands. A receiving device checks no
  authorization; the author's device and the deployment do.
- **No write is lost.** Each device pushes its own writes. A device that cannot reach the
  deployment hands its unsent writes to a linked peer that can, which pushes them as that device's
  and gives back what it has not pushed when their link ends; with every device online, nothing
  crosses this way and linking costs the deployment nothing extra.
- **Peers see what writes wrote.** A peer sees the rows and fields another device's runs wrote,
  never their arguments or identity claims. [Sealed fields](./sealed-fields.md) travel as the
  envelopes the author's store holds and open on a peer only under the keys it holds, as the
  deployment's copy does; the keyring records a peer needs travel over the link too.
- **Leaving drops what is not settled.** Once the account's keyring stops naming this device, or
  it signs out, the store drops every write of another device that the deployment has not
  answered, leaving the store as the deployment last answered it; this device's own writes are
  untouched. A peer that vanishes leaves its writes in place until they settle.

## Who links

A device's peers are the other devices of the user signed in on it, as the deployment's
directory lists them: each device writes its own row, signed by the device's key, once it is
signed in. A device signed in as another user, a signed-out device and a removed one link to
nobody. Removing a device from the account (`keys.remove`, [Your device's
keys](./sealed-fields.md#your-devices-keys)) stops its links as well.

Two devices link only when they run the same link contract and the same schema. A link refused is
`EMBEDDED_PEER_REFUSED`, its reason the `refused` of `client.peers()`: `contract` (another link contract),
`schema` (another schema), `identity` (a key the directory does not list for this user) or `limit`
(a frame past a bound). Both devices keep their writes, and each reaches the deployment on its own.

## Rooms

A table with an `e.audience(v.id(table))` or `e.sealed(validator, audience)` field shares its
rows with the audience's members, users of other accounts as well as your own: each audience row
is a **room**, and its members' devices link to each other as one user's devices do.

**Everyone in a room sees every row of it on their devices.** Each write to a room's rows
reaches every current member's devices whole, every field of every row of every table that names
the audience, and the audience row itself, whatever your queries return to that member. Put
private data in a different room or table: a row or field one member must not read belongs in
another room, or in a table that names no audience. Online, your queries still answer what the
deployment answers; only what crosses between members' devices is decided by membership. A
member removed from the audience receives nothing from a device that has learned of the removal
from the deployment or made it itself. With no deployment in reach, a member one device removed
still receives over a link what other devices write or relay, until the deployment orders the
removal.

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

With it unset, devices link over the local network only. An entry that is not an http or https
URL is refused `EMBEDDED_DEFINITION`.

| Host                    | Local network                                                                          | Relay                        |
| ----------------------- | -------------------------------------------------------------------------------------- | ---------------------------- |
| Browser                 | none: a page has no UDP                                                                | every link, over a WebSocket |
| Node, Bun               | Bonjour on macOS; none on Linux, where every link is by relay                          | yes                          |
| iOS, React Native (iOS) | Bonjour; the app's `Info.plist` declares the service ([iOS](../platform/ios.md))       | yes                          |
| Android (Kotlin)        | `NsdManager`; below API 34 a device advertises but does not browse, and dials by relay | yes                          |
| React Native (Android)  | none yet                                                                               | every link                   |

## Running a relay

A relay forwards encrypted QUIC packets between two devices that have no direct path, and it
cannot read them. Any [`iroh-relay`](https://github.com/n0-computer/iroh/tree/v1.7.0/iroh-relay)
1.7.0 server can do it, since devices speak its relay protocol v3.

Every TLS handshake a device makes, to another device or to a relay, uses the post-quantum hybrid
key exchange X25519MLKEM768 and nothing else, so a relay's TLS must offer it. iroh-relay 1.7.0 and
n0's relays do. A device built against another iroh release, or another app version whose peer
protocol differs, is refused with `EMBEDDED_PEER_REFUSED` reason `contract` on both sides at once.

### For development: n0's public relays

n0 runs four free relays open to every iroh endpoint. They need no account and no token:

```sh
npx convex env set CONVEX_EMBEDDED_RELAYS https://use1-1.relay.n0.iroh.link,https://usw1-1.relay.n0.iroh.link,https://euc1-1.relay.n0.iroh.link,https://aps1-1.relay.n0.iroh.link
```

They are fine for development and demos, but not for production. They have no SLA, they
rate-limit traffic, they support only the latest iroh release, and they see connection metadata.
n0 advises against using them for production or for sensitive data.

### For production: our relay, admitted by your deployment

Run `convex-embedded-relay`, one per region. It is the `iroh-relay` 1.7.0 server with one change:
it lets a device connect only while your deployment's directory lists that device's key, and it
drops the connection as soon as the directory stops listing it. Devices hold no relay token, and
browsers need none either.

1. Export `admit` beside `push` in `convex/embedded.ts`:

   ```ts
   export const { push, admit } = embedded;
   ```

   `embedded:admit` answers `true` if any user's directory lists a key, and `false` if not, with
   one indexed read.

2. Build the relay with `node tools/build.ts relay`, which writes
   `target/relay/release/convex-embedded-relay`, and run it with your deployment's URL, the
   address to serve on, and the URLs devices reach it by:

   ```sh
   convex-embedded-relay https://<deployment>.convex.cloud 0.0.0.0:80 https://relay-use1.example.com
   ```

   It serves plain HTTP; put it behind a proxy that terminates TLS for those URLs (Caddy, a load
   balancer, or your platform's edge) and offers the X25519MLKEM768 key exchange, which Caddy and
   Cloudflare do by default. Devices offer no other, so a proxy without it refuses every device.
   Open TCP to the proxy; the relay needs no UDP port.

3. List your relays in `CONVEX_EMBEDDED_RELAYS`:

   ```sh
   npx convex env set CONVEX_EMBEDDED_RELAYS https://relay-use1.example.com,https://relay-euc1.example.com
   ```

For each connection the relay holds one subscription to `embedded:admit` for the device's key. It
admits the connection on the first `true`, and closes it on the next answer that is not, which
arrives when the transaction that removed the device commits. Removing a device from its account
(`keys.remove`) and retiring a replica both delete its directory row in that transaction, so the
device is dropped from the relay at that commit, not at its next connect. A device that removed
itself closes its own relay connection when it sees its row go. Re-adding the device lists it
again.

You don't need a shared secret between the relay and the deployment. A device's key is public
anyway: every relay it connects to, every peer it dials and every host on its local network sees
it. So `admit` only tells a caller whether a key it already knows belongs to one of your devices.
It never reveals which user the device belongs to, and nobody can find keys by guessing among
2^256 of them.

Admission only lets a device use the relay and never links it to anyone: its peers refuse a
removed device's links whatever the relay does. A device connects to a relay only after the
directory lists its key, so its first connection is never refused for arriving before its own
row. To stop a device that someone still holds a live sign-in for, revoke its session at your auth
provider too: a modified client under a live token can mint a new key and list it.

Where to host a relay. A relay is a single process with long-lived WebSockets:

| Host                              | Cost per region         | Notes                                                                       |
| --------------------------------- | ----------------------- | --------------------------------------------------------------------------- |
| AWS Lightsail or EC2 (`t4g.nano`) | about $5–7 a month      | One small VM, with Caddy in front for TLS.                                  |
| Fly.io                            | about $4–6 a month      | Fly's edge terminates TLS; the relay serves the internal port.              |
| Cloudflare Containers             | about $5 a month and up | The Worker in front terminates TLS and forwards the WebSocket to the relay. |

Platforms that can't keep both ends of a connection in one process, or that drop binary WebSocket
frames, can't run a relay. That rules out Vercel Functions and AWS API Gateway WebSockets.

## Further reading

- [Guarantees](./guarantees.md), what a write means after a crash, a power cut or a refusal.
- [Errors](../reference/errors.md), `EMBEDDED_PEER_REFUSED` and the other codes.
- [The endpoint crate](../architecture/crates/endpoint.md), the peer endpoint behind every host.
