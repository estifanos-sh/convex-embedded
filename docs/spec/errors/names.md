# Names

An error's `name`, and how a failure crosses the core's wire.

## Convex

A typed error from input Convex refuses with a plain `Error` (a `ctx.db` value or page options, a
cursor, a limit) keeps its class and `code` but is named `Error`, so `error.name`, `String(error)` and
the stack header read as on Convex.

## Thrown

A failure the core reports from a handler carries the thrown error's `name` to the host's typed error;
one the host raises on such input names `Error`.

## Embedded

An error without a Convex counterpart (a closed client, a store's) keeps its `ConvexEmbedded...` name,
as does a refusal of a handler's call (`EMBEDDED_FIELD_PENDING`), which the handler sees, and lets
through, as `ConvexEmbeddedError`.

## Failure

A failure crosses the core's wire as a record, never text to parse: `Failure` carries the code (none
for an application's error), `refusal`, words, the application error's `name`, and `ConvexError`
`data`, which without a code marks a `ConvexError`.

## Host

A host's failed effect is a `HostFailure`: a `kind` (`network`, `refused`, `cancelled`, `provider`)
and words.

## Port

A refused port call reaches its handler as an `Error` with `code` and `refusal` properties, kept by a
throw that lets it through.

## Json

A native call answering no record (open, close, delete) hands its host the record as one JSON object
of code, refusal and message.
