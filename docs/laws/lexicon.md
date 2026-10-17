# Lexicon

The naming contract for public APIs, component functions, storage interfaces, and bindings. A
deliberate vocabulary change updates it in the same change. Convex APIs, generated code, external
protocols, and tool configuration keep their native spelling.

## Patterns

- Entity verbs: `get`, `list`, `create`, `update`, `upsert`, `remove`. The application names its
  functions with them: `documents.body`, `documents.updateBody`.
- Storage verbs: `read`, `write`, `delete`, `clear`, `encode`, `decode`, `has`, `push`, `pull`.
  Native Convex primitives (`ctx.db.patch`, `ctx.db.delete`, `query`, `mutation`, `action`) keep
  their names.
- Receivers are one-word nouns and compose as `noun.noun.verb` (`watch.open`, `query.run`,
  `store.fields.read`). Shared runtime state is built once (`Core`) and handed to receivers
  whole, never as a bag of callbacks.
- Derivable state is a getter on the object that owns it (`change.empty`); there are no `is*`
  functions.
- A decoder takes untrusted input and returns the typed value or `undefined`; a wire decoder
  throws a typed refusal instead. It is `X.decode` when `X` is a class (`ReplicaId.decode`;
  Rust `Id::decode`), and `decodeX` when `X` is a record or union (`decodeStanding`).
