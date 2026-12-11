---
title: endpoint
description: The iroh-compatible peer endpoint, sans-I/O, which the native loop and the browser's module both run.
---

`crates/endpoint` is iroh 1.7.0's endpoint, vendored and timer-free, compatible with stock iroh
networks: n0's relays or a self-hosted `iroh-relay`. `Endpoint` is a step function over
`noq-proto`, sans-I/O QUIC with multipath, n0's NAT traversal and address discovery, under iroh's
TLS (raw Ed25519 public keys, `tls.rs`) with the post-quantum hybrid X25519MLKEM768 as its one key
exchange (`GROUPS`), a peer's and a relay's alike; a link is one connection and its bidirectional streams,
each a reliable ordered stream of bytes: the principal stream, 0, and one for each room both ends
hold, which `open` starts and `Streamed` reports. It owns no socket, thread or timer: its host hands it datagrams,
relay bytes and the time, and performs what it owes. Peers are dialed by an explicit address (key,
direct addresses, the relay), never through pkarr or DNS.

## The relay's two carriers

`relay.rs` speaks the relay's protocol (`iroh-relay-v3` alone: the challenge signed under the
endpoint's key together with the relay URL it dialed, then datagram, ping and pong frames) over one
of two carriers, chosen when the socket opens (`Carrier`):

- **A byte stream** (the `stream` feature, `Carrier::Stream`): the native loop's TCP socket, over
  which the endpoint itself writes the WebSocket upgrade and its frames, with TLS through rustls
  and the WebPKI roots for `https`, and QUIC address discovery against the relay. `crates/host`
  enables it.
- **A WebSocket** (`Carrier::Socket`): the browser worker's own `WebSocket`, which does the upgrade
  and TLS; one binary message is one relay frame (`relay_message` in, `relay_out` owes the
  messages and where each ends). The browser's module (`crates/node`, `web/endpoint.rs`) uses it,
  relayed only: no UDP, no address discovery. When the worker opens its socket, at which URL
  (`relay_socket`: `relay` under the relay URL's path, its token as the `token` query parameter,
  since a page cannot send an `Authorization` header), and when it lets it go is `socket.rs`'s `Socket`, the
  socket's states (down, waiting out the reconnect, dialing, open) each ended by an event.

Each of iroh's clocks is an event here: the holepunch interval is a NAT traversal round started by
a change to the address book (`learned`) or an address the peer advertises (n0's `ADD_ADDRESS`,
QUIC's `CallMeMaybe`); the relay's ping tracker is its socket's close or error; address
discovery's refresh is a network change (`network_changed`); QUIC's loss and probe deadline is the
host's one timer (`deadline`). A relay socket that reached the relay and closes is dialed again
after Convex's reconnect backoff (`Backoff`, on `value::Clocks`: doubled for each socket in a row
the relay closed before serving it a frame, jittered by up to half), which a network change or,
in the browser, the page becoming visible ends.

## A link's life

`peer.rs` holds a link from its dial or accept until it opens or ends: one state union (`State`)
and one total step (`State::step`, an `Event` in, the state and its `Effect`s out), the port of
`lean/Embedded/Peer.lean`, whose theorems prove it. The endpoint holds the link through its
handshake and gives its open and its end; the scopes take it from the open. An event a state does
not take changes nothing.

## Where it sits

- **Depends on:** `value`, `noq-proto`, `rustls` and `ring`, `blake3`, `bytes`, `getrandom`;
  `webpki-roots` with `stream`.
- **Used by:** `kernel` (the scopes' links), `remote` (the link machine, over `endpoint::peer`'s events),
  `host` (with `stream`, behind its `endpoint` feature: the UDP and relay sockets on the loop's
  poll, and DNS-SD), `node`'s browser module (the relay over the worker's WebSocket,
  `packages/embedded/src/browser/endpoint.ts`), and `bench/peer`.

## Invariants

- **Every wait ends on its event**: the endpoint names its next deadline and never reads a clock
  (`docs/spec/principles.yaml`, Events).
- **A link's key is proven by TLS on both ends** before it opens (`docs/spec/sync/peers.yaml`).
- **One implementation**: the native and the browser endpoint are this crate; only the relay's
  carrier differs.

## Where the cost lives

- A relayed frame in the browser crosses the module boundary twice: the worker copies the socket's
  message in, and the module's reply carries each frame it owes, which the worker sends as a view.
- The relay's outbound bytes are one buffer and the offsets where each message ends, cleared each
  exchange.
