# Admit

How `setAuth` and `clearAuth` admit a client's identity, and what `onChange` reports.

## Withdrawn

Both withdraw the client's identity at once: local queries, mutations, actions and uploads wait and
watches load (published once a watch, every host) until the next is admitted, none running as the
old identity or in its partition.

## Remade

A watch opened before its provider's first source is made again as the provider by that source.

## Clear

`clear` admits signed out at once, offline.

## Set

`set` admits the identity negotiated in a session under the provider, moving to its partition; until
then only the store's identity is admitted, when the token names its issuer and subject
(`tokenIdentifier`, unverified, never to enter a partition), so a same-user start or refresh runs
offline and any other waits.

## First

Before the first `set` or `clear` the client runs as the store's last accepted identity; a signed-in
store starts no replication session, a signed-out one replicates at once.

## Unconfigured

With no deployment, a provider naming another identity refuses every call `EMBEDDED_OFFLINE`.

## Inputs

A client arrives (`Input::Arrive`) and its provider is numbered; the host sets its source
(`Input::Auth`, each replacing the last); the core asks a token (`Effect::Auth`, `Input::Token`), reads who it names, and
holds the provider's calls and watches until then (`Stand::Provider`); `onChange` is
`Effect::Identity`.

## Reported

`onChange` reports once per `set`, for the current source, `clear` reporting nothing: `true` when
admitted, `false` when the provider names no one (a null token then a null forced refresh, signing
out) or the deployment refuses it (a forced refresh after `AuthError` returns the refused token, or
fresh tokens refused past two confirmations: the session runs unauthenticated, signed out); a provider
awaiting the deployment reports nothing.
