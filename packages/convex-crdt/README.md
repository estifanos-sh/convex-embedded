# `@estifanos-sh/convex-crdt`

Opinionated CRDT primitives designed around Convex transactions and bounded document reads. The
package root currently exports only the reviewed causal identity types: scoped, copy-owned
`{ bytes: ArrayBuffer, key }` tokens whose private nominal brand prevents application construction.
`key` is stable equality/UI-key currency; diagnostic strings and raw protocol identities are not
public authority. Importing the package adds no runtime code. The portable versioned protocol model, slow semantic subject, and canonical codec are
build-only conformance surfaces exercised against the complete corpus in real Chromium; none are
published. A production merge engine will be added only after the remaining shared Rust/TypeScript
implementation gates are reviewed and accepted.
