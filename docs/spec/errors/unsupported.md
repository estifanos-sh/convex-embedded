# Unsupported

What of Convex's surface a device refuses `EMBEDDED_UNSUPPORTED`, when constructed or called, rather
than ignores; to an application the client is Convex's `ConvexReactClient`.

## Socket

Options for a socket or token clock the device lacks are refused (`webSocketConstructor`,
`onServerDisconnectError`, `reportDebugInfoToConvex`, `authRefreshTokenLeewaySeconds`, `expectAuth`,
`initialAuthTokenReuse`): the socket opens where the store runs, and the core fetches a token when
asked.

## Prewarm

`prewarmQuery`'s `extendSubscriptionFor` is refused: a prewarmed query is held until its first answer.

## Paginated

`usePaginatedQuery_experimental` is refused (queries/pagination.yaml, Experimental).

## Opfs

A browsing context without OPFS is refused naming it: the store is durable or does not open.

## Url

A device-only client's `url` is `EMBEDDED_OFFLINE`.

## Jwt

A device's `ctx.auth.signJwt` is refused, no device holding the deployment's key; the deployment's run
signs as Convex does.
