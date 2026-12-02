---
title: seal
description: End-to-end sealing on the device, its keys, keyrings, wraps, sender records and sealed values in layouts frozen for good.
---

`crates/seal` is what makes a sealed field readable by its audience's devices alone. It derives a
device's keys from its replica's Ed25519 seed, verifies keyrings (each a signed hash-chain log of
members and generations of an X25519 key), wraps a generation to each member with HPKE, signs
sender records, and seals and opens values, log rows, files, link codes and labels. It knows
nothing of the store, the wire or the deployment: `crates/kernel` holds the keyrings a partition
reads and seals a call's arguments, and `crates/remote` reads and appends keyring entries.

## The idea

The deployment stores, orders and authorizes a sealed field without reading it: it holds an
envelope, `version ‖ generation ‖ sender ‖ nonce ‖ AES-256-GCM-SIV(padded value) ‖ tag`
(`docs/spec/fields/sealed.yaml`, Envelope). Whoever can read a generation's key is decided by the
keyring's log, which every member's device verifies itself, so a deployment that substitutes a key
or a member is caught by a signature or a hash it cannot forge. A device's one published key both
signs and receives wraps: its X25519 key is derived from its Ed25519 key, whose public half anyone
maps to the X25519 one (RFC 7748's birational map).

[AES-GCM-SIV](https://www.rfc-editor.org/rfc/rfc8452) is the one AEAD of values, rows, links, codes and labels: a nonce repeated under a key, as
a device restored from a backup repeats a counter, leaks only whether two sealed plaintexts are
equal. Every plaintext is padded to its Padmé length, so the length an envelope shows leaks little
of the value's (`docs/spec/fields/sealed.yaml`, Padded). Wraps are [HPKE](https://www.rfc-editor.org/rfc/rfc9180) base mode, single shot, their
info binding the keyring's root, the key's id and the recipient, so a wrap moved to another keyring,
key or member does not open.

Every key, nonce and HPKE ephemeral comes from the sealing stream (`Entropy`), a sub-stream of the
core's entropy whose every draw replaces the secret it was keyed by, so a memory image of a running
core yields no key drawn before it (`docs/spec/sync/keys.yaml`, Entropy). No call reads the
operating system.

## Where it sits

- **Depends on:** `value`; `aes-gcm-siv`, `hpke`, `ed25519-dalek`, `hkdf`, `sha2`, `rand_core`,
  `zeroize`.
- **Used by:** `kernel` (keyrings, sealed arguments and answers, the device's key), `remote`
  (keyring reads and appends, sealed writers), `host` (the device's seed for its endpoint, behind
  its `endpoint` feature), and the bench crates. On the deployment, the keyring's appends and
  reads are the generated `_embedded/keyrings` module (`packages/embedded/src/keyrings`), which
  authorizes and orders entries; members' devices verify them here.

## Main types

| Item                       | Role                                                                                                         |
| -------------------------- | ------------------------------------------------------------------------------------------------------------ |
| `Seed`, `Device`           | a device's Ed25519 seed, as its host's secret slot holds it, and the X25519 key derived from it              |
| `Key`, `Holder`            | a generation or a sender key: 32 secret bytes and the id that commits to them; an X25519 secret and public   |
| `Log`, `Held`              | a keyring's log as one device verified it (`verify`, `extend`), and what a verifier holds beside it          |
| `wrap`, `unwrap`           | a generation wrapped to a member's X25519 key, and opened against the id the log names                       |
| `Bound`, `Place`           | an envelope's additional data, and where a sealed plaintext sits (a value, a log row)                        |
| `Stream`                   | one file's envelope: its chunks sealed and opened under one cipher and header                                |
| `Code`, `label`, `unlabel` | a link or recovery code, and a device's sealed label of itself                                               |
| `Fingerprint`              | an account root's text, as a QR carries it                                                                   |
| `Entropy`                  | the ratcheted sealing stream                                                                                 |
| `layout`                   | the frozen layouts of entries, wraps, sender records and anchors (generated)                                 |
| `SealError`                | what sealing refuses; `EMBEDDED_SEALED` once a call reaches it, a length past Convex's bound `limitExceeded` |

## Generated files

`node tools/generate.ts` writes `layout.rs`, the types and binary codecs of the sealed layouts,
from their one declaration, `packages/embedded/src/contract/seal.ts`, and folds them into the
`storage` and `host` contract identities, so a change rotates both. Everything else is
hand-written. See [contracts and generated code](/architecture/contracts).

## Invariants

- **Frozen layouts.** Envelopes, wraps, sender records and keyring entries are laid out once and
  read by every later version; a later layout is another version beside it
  (`docs/spec/fields/sealed.yaml`, Frozen).
- **Separated keys.** A key's X25519 scalar, its AEAD key and its id are expanded under their own
  labels from its one secret, and signatures are made under their own context, apart from every
  other use of the device's seed (`docs/spec/sync/keys.yaml`, Separated, Keyring, Sender).
- **Strict verification.** Signatures are verified strictly, and a wrap to an X25519 key of small
  order is refused (`docs/spec/sync/keys.yaml`, Strict).
- **An envelope that does not authenticate is never shown**: it waits for the sender record that
  could still open it (`docs/spec/fields/sealed.yaml`, Envelope).
- **Secrets are wiped** as they drop: seeds, codes, keys and every keyed SHA-256 state.

## Where the cost lives

- Sealing adds 38 bytes to a value's padded plaintext and 18 to a log row's below a keyring's
  128th generation; a row's nonce is its counter, never carried.
- A verifier holds each generation's id, public half and link, and who signs under it as spans
  (an account's tenure, an audience's wrap spans), so it holds N members plus the changes, never a
  member list a generation.
- An opener tries each admitted sender of the generation an envelope's handle names, in id order.

## Further reading

- [RFC 8452](https://www.rfc-editor.org/rfc/rfc8452), AES-GCM-SIV: nonce-misuse-resistant authenticated encryption.
- [RFC 9180](https://www.rfc-editor.org/rfc/rfc9180), Hybrid Public Key Encryption: the wraps.
- [RFC 7748](https://www.rfc-editor.org/rfc/rfc7748), Elliptic Curves for Security: X25519 and the map from Ed25519.
- [Sealed fields](/features/sealed-fields) for how an application uses them.
