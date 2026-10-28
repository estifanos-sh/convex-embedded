# Switch

A mid-session auth change, authenticated in place.

## InPlace

The running session sends `Authenticate` with the new token on its socket and reads the identity the
deployment accepts; connection, queries and reconnect state carry on, counting no connection
(`connectionCount`) or failure (`connectionRetries`). A socket still opening reopens under the new
token, the replaced provider's forgotten.

## Paused

Until that identity answers, the session sends no push, walks no upload or download and takes up no
answer, holding them; a request sent before is answered on its own socket, never resent.

## Kept

An identity in the same partition (same subject, refreshed token, signed out to signed out) takes the
held answers up, resends what a new connection passed by, and continues.

## Ends

An identity in another partition drops them and ends the session, with no backoff or failure; its
unanswered writes stay queued in their partition, and a session on the new one replaces it, as one
does for a move made any other way. A session whose store moved under it (a sign-in or sign-out
whose identity the device already holds) ends alike at its next store job, closed, never a failure
the watches read as the deployment out of reach.

## Requests

Mutations and actions asked during the pause go only after the new `Authenticate`, in order.

## Dropped

A socket dropping in the pause ends nothing: the next socket of the reconnect clock reads the
identity again, resends the token, and runs the `AuthError` retry and sign-out; a first identity read
waits through drops alike.

## Resume

The pause ends only on the identity's answer, the provider failing to give a token, `stop` or another
change; a session that cannot read the identity (no token, a refusal) starts again under the new provider.

## Core

The core does all this; a host only sets its client's source.

## Reconnect

A plain reconnect resends the last token without refresh; a host is asked again only for a new source
or, forced, after a refusal, so no host keeps a token.

## Stale

An `AuthError` of a version the session moved past, or one the token update did not cause while a
token awaits confirmation, refuses nothing and restarts no socket.
