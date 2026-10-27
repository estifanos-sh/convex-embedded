# Frames

Inbound frames, bounded by the driver taking them.

## Credit

A host queues each received frame under the driver's socket number, and the driver takes the next only
on the credit it grants (`Effect::Receive`).

## Taken

The host is answered once the driver took the frame or the core let it go unread (`taken`, or
`cem_frame`, which a mobile socket's reader thread waits on).

## Window

A host that can hold its socket back reads on only then, so untaken frames wait in the socket's TCP
window.

## Coarser

The deployment computes a transition only while fewer than two wait to send
(`SYNC_MAX_SEND_TRANSITION_COUNT`), the next covering everything since, so a slow reader loses nothing.

## Timeout

The deployment closes a socket silent 120 s (`CLIENT_TIMEOUT`); the driver reconnects.

## Browser

The browser has no inbound backpressure, `WebSocketStream` being Chromium's alone: it queues each frame
on arrival, one copy, behind the deployment's two-transition bound.
