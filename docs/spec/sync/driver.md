# Driver

Replication as a state machine its host advances (`crates/remote/src/driver`): its waits and clocks.

## Inputs

The host hands the driver inputs (calls, socket frames and closes, completions, network changes, the
wake instant) and performs the effects it answers; a completion names its operation or socket, and one
answering nothing current is dropped and counted (`stale`).

## Installed

A start the host gives beside its install and arrival dials once the install has answered and, for a
store that holds an identity, once a provider holds the session: the core holds the dial for both
events, so a host never awaits them before it starts.

## Modified

Query-set modifications a turn queues go out as one `ModifyQuerySet`, a modification joining the last
queued message only while it is a `ModifyQuerySet` unsent, so a mutation queued between two keeps its
place in the order.

## Timerless

The driver keeps no timer and waits on nothing but the store; each wait ends on a named input.

## RoundTrip

A round trip (page, snapshot, push, an upload's reservation or binding, the identity read) ends on its
answering frame: the session resends every query and unanswered mutation on each connection, so a wait
always names a live request.

## Post

An upload's POST ends only on its answer, which outlives its driver, whose close settles once every
POST it issued answered.

## Ends

A connect ends on completion or close, a token on the provider's answer, a wait after a failure (lost
socket, untyped push failure, refused page or entry, failed transfer walk) on the reconnect clock or
the network coming up, a wait for the network on its coming up.

## Lost

A connect failing before its socket opens is a lost socket.

## Released

A socket the core drops while connecting (network down, silence) is released by its host at once: a
browser opens one connection to a host at a time (RFC 6455, 4.1), so a hung handshake would block the
next.

## DownAtStart

A page whose network hint is down as it starts its worker says so with its deployment: the worker
dials nothing as it loads and the core holds its first start for the network (WebKit keeps a
handshake told to close about five seconds).

## Clocks

Exactly three clocks remain, Convex's own, all in the core (`crates/remote/src/driver/clock.rs`,
whose `Cause` admits no fourth): reconnect backoff, socket silence, and the store's next deadline.

## Backoff

The backoff's first wait follows how the last connection ended, per `WebSocketManager.nextBackoff`
(100 ms after the client's own close, a `serverDisconnectErrors` prefix's first wait, else 1 s),
doubling per failure in a row to 16 s, jittered up to half either way from the core's entropy, running
only while the network is up.

## Reset

Its failures start over once the session synced past its last reconnect
(`hasSyncedPastLastReconnect`) and everything failed since succeeded.

## Silence

A socket silent 60 s is closed and reconnected; silence counts from connect, open and each frame taken,
only while the core waits on it, never while backpressure holds a frame.

## Deadline

The store's deadline is a scheduled job's time, after which the core leases one due job at a time,
each ending on the host's `finished`, or a finished job's expiry (mutations/scheduler.md, Deadline).

## Wake

The core does the clocks' arithmetic, its idle step naming the earliest monotonic wake and why
(`Step::Idle { wake }`); a host keeps one timer, re-armed by each step.

## Network

A browser's network change is what `navigator.onLine` reads at an `online` or `offline` event, never
the event alone: Chromium fires `online` at a document navigating away while emulated offline.

## Held

The reconnect clock outlives the client that armed it; the core holds a start while the network is
down or it runs.
