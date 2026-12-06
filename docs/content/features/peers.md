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

## Running a relay

A relay is a stock [`iroh-relay`](https://github.com/n0-computer/iroh/tree/v1.4.1/iroh-relay)
server. It forwards encrypted QUIC packets between two devices that have no direct path, and it
cannot read them.

### For development: n0's public relays

n0 runs four free relays open to every iroh endpoint. They need no account and no token:

```sh
npx convex env set CONVEX_EMBEDDED_RELAYS https://use1-1.relay.n0.iroh.link,https://usw1-1.relay.n0.iroh.link,https://euc1-1.relay.n0.iroh.link,https://aps1-1.relay.n0.iroh.link
```

They are fine for development and demos, but not for production. They have no SLA, they
rate-limit traffic, they support only the latest iroh release, and they see connection metadata.
n0 advises against using them for production or for sensitive data.

### For production: your own relay, admitted by your deployment

Run `iroh-relay` yourself, one per region. It lets a device connect only if your deployment's
directory lists that device's key. Devices hold no relay token, and browsers need none either.

1. Expose the component's HTTP route by installing it with an `httpPrefix` in
   `convex/convex.config.ts`:

   ```ts
   app.use(embedded, { httpPrefix: "/embedded/" });
   ```

   The route is `POST /embedded/relay` on your deployment's HTTP actions URL
   (`https://<deployment>.convex.site/embedded/relay`). For each connection, the relay sends it the
   device's key in an `X-Iroh-Endpoint-Id` header. The route answers `true` if any user's directory
   lists that key, and `false` if not. It costs one indexed read.

2. Point the relay's `access.http.url` at that route. This is the only setting the relay needs
   from Convex Embedded. A config file for a VM that terminates its own TLS:

   ```toml
   enable_quic_addr_discovery = true
   
   [tls]
   cert_mode = "LetsEncrypt"
   hostname = "relay-use1.example.com"
   contact = "ops@example.com"
   
   [access.http]
   url = "https://<deployment>.convex.site/embedded/relay"
   ```

   Run it with `iroh-relay --config-path config.toml`. You can use the `n0computer/iroh-relay`
   image, or build the binary with `cargo build -p iroh-relay --features server`. Open ports 80
   and 443 over TCP, and UDP 7842 for address discovery.

3. List your relays in `CONVEX_EMBEDDED_RELAYS`:

   ```sh
   npx convex env set CONVEX_EMBEDDED_RELAYS https://relay-use1.example.com,https://relay-euc1.example.com
   ```

You don't need a shared secret between the relay and the deployment. A device's key is public
anyway: every relay it connects to, every peer it dials and every host on its local network sees
it. So the route only tells a caller whether a key it already knows belongs to one of your
devices. It never reveals which user the device belongs to, and nobody can find keys by guessing
among 2^256 of them. You can still set `access.http.bearer_token`; the route ignores it.

Admission is checked when a device connects. A retired device is refused at its next connect, but
a connection that is already open stays open until it closes. A device you remove from the account
may still connect while its directory row exists, but its peers refuse its links all the same:
admission only lets a device use the relay, and never adds it to a session. A device connects to
a relay only after the directory lists its key, so its first connection is never refused for
arriving before its own row.

Where to host a relay. A relay is a single process with long-lived WebSockets, plus UDP if you
want address discovery:

| Host                              | Cost per region         | Notes                                                                                                                                                               |
| --------------------------------- | ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| AWS Lightsail or EC2 (`t4g.nano`) | about $5–7 a month      | One small VM with the image; the relay gets its own certificate from Let's Encrypt.                                                                                 |
| Fly.io                            | about $4–6 a month      | Add a dedicated IPv4 ($2 a month) for UDP; Fly doesn't officially support QUIC over UDP, so address discovery may not work there.                                   |
| Cloudflare Containers             | about $5 a month and up | No inbound UDP, so set `enable_quic_addr_discovery = false`, leave out `[tls]` and let the Worker in front terminate TLS. Relaying works without address discovery. |

Platforms that can't keep both ends of a connection in one process, or that drop binary WebSocket
frames, can't run a relay. That rules out Vercel Functions and AWS API Gateway WebSockets.
Browsers never use address discovery, since they have no UDP.

## Further reading

- [Guarantees](/features/guarantees), what a write means after a crash, a power cut or a refusal.
- [Errors](/reference/errors), `EMBEDDED_PEER_REFUSED` and the other codes.
- [The endpoint crate](/architecture/crates/endpoint), the peer endpoint behind every host.
