import type { Frozen } from "../../../../docs/spec/fields/sealed.yaml";
import type { Keyring } from "../../../../docs/spec/sync/keys.yaml";

/**
 * The sealed layouts, the one declaration of them: a keyring's log entries and their ops, a wrap,
 * a sender record, an envelope's header and what a value's envelope names beside it ({@link Keyring}). `tools/generate.ts` generates their
 * types and binary codecs (`crates/seal/src/layout.rs`) and folds them into the `storage` and
 * `host` identities.
 *
 * Every layout here is frozen ({@link Frozen}): a member's device wrote it under a key no later
 * version can re-seal, so a change is a new layout beside this one, never an edit of it, but
 * before release, which added `approved`, then `invite`, `invited` and `anchor` to `Op`, `via` to
 * `Add`, `inviter` to `invited`, the `Anchor` in the inviter's account log an invite's void is
 * read at, `successions` and `generations` to `succeeds`, what the row's roots before it held,
 * and `from` to `Body`, the place and digest of the entry of the succeeded log an entry re-appends
 * ({@link Frozen}). A
 * `Name`'s strings are bounded by Convex's own identifier and id lengths, and a longer one is
 * refused `limitExceeded`, never cut. A wrap's keyring, key, member and recipient, and a sender
 * record's keyring, generation and sender key, are the row's columns its signature or HPKE info
 * binds, so the layouts carry none of them twice. An audience's `Add` of an account after its first
 * `Key` names the account generation it is wrapped to, signed, so no wrap row decides who signs.
 * Every audience entry, and no account entry, carries its signer's `Anchor`: the length and tip of
 * its account's log as the signer held it when it signed, so a verifier tells an entry signed
 * before the signer's `Remove` from one signed after it.
 */
export const SEAL_DECLARATION = {
  root: "Entry",
  types: {
    Kind: { values: ["device", "link", "recovery", "account", "sealer"] },
    Member: { fields: { kind: "Kind", key: "b32" } },
    Name: {
      tag: "kind",
      variants: { account: { user: "str" }, audience: { table: "str", row: "str" } },
    },
    Link: { fields: { nonce: "b12", sealed: "b48" } },
    Op: {
      tag: "op",
      variants: {
        root: { name: "Name", member: "Member" },
        add: { member: "Member", recipient: "b32?", via: "b32[]" },
        remove: { member: "Member" },
        key: { id: "b16", recipient: "b32", members: "b32", prev: "Link?" },
        pin: { root: "b32" },
        reset: { keep: "b32" },
        named: { row: "str" },
        linked: { key: "b32", nonce: "b12", sealed: "b32" },
        labeled: { nonce: "b12", sealed: "bytes" },
        succeeds: {
          root: "b32",
          length: "u32",
          tip: "b32",
          successions: "u32",
          generations: "u32",
        },
        approved: { member: "b32", proof: "b32" },
        invite: { key: "b32", recipient: "b32" },
        invited: {
          member: "b32",
          recipient: "b32",
          invite: "b32",
          proof: "b64",
          inviter: "Anchor",
        },
        anchor: {},
      },
    },
    Anchor: { fields: { length: "u32", tip: "b32" } },
    Body: {
      fields: { prev: "b32", signer: "b32", anchor: "Anchor?", op: "Op", from: "Anchor?" },
    },
    Entry: { fields: { body: "Body", signature: "b64" } },
    Wrap: { fields: { enc: "b32", sealed: "b48" } },
    Sender: { fields: { signer: "b32", writer: "b16", wrap: "Wrap", signature: "b64" } },
    Header: { fields: { version: "u32", generation: "u32" } },
    Named: { fields: { sender: "b8", nonce: "b12" } },
  },
};
