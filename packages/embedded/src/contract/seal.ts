import type { Frozen, Layouts, Suited } from "../../../../docs/spec/fields/sealed.yaml";
import type { Keyring } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Layouts}, {@link Keyring}, {@link Frozen}, {@link Suited} */
export const SEAL_DECLARATION = {
  root: "Entry",
  types: {
    Kind: { values: ["device", "link", "recovery", "account", "sealer"] },
    Member: { fields: { kind: "Kind", key: "b32" } },
    Name: {
      tag: "kind",
      variants: {
        account: { user: "str" },
        row: { table: "str", row: "str", keyed: "bool" },
      },
    },
    Public: { fields: { suite: "u32", key: "bytes" } },
    Link: { fields: { nonce: "b12", sealed: "b48" } },
    Op: {
      tag: "op",
      variants: {
        root: { name: "Name", member: "Member", public: "Public?" },
        add: { member: "Member", recipient: "b32?", via: "b32[]", public: "Public?" },
        remove: { member: "Member" },
        key: { id: "b16", recipient: "Public", members: "b32", prev: "Link?" },
        pin: { root: "b32" },
        reset: { keep: "b32", public: "Public" },
        named: { row: "str" },
        linked: { key: "b32", nonce: "b12", sealed: "b32", public: "Public" },
        labeled: { nonce: "b12", sealed: "bytes" },
        succeeds: {
          root: "b32",
          length: "u32",
          tip: "b32",
          successions: "u32",
          generations: "u32",
        },
        approved: { member: "b32", proof: "b32", public: "Public" },
        invite: { key: "b32", recipient: "Public" },
        invited: {
          member: "b32",
          recipient: "b32",
          invite: "b32",
          proof: "b64",
          inviter: "Anchor",
        },
        anchor: {},
        joined: { nonce: "b12", sealed: "b112" },
      },
    },
    Anchor: { fields: { length: "u32", tip: "b32" } },
    Body: {
      fields: {
        suite: "u32",
        prev: "b32",
        signer: "b32",
        anchor: "Anchor?",
        op: "Op",
        from: "Anchor?",
      },
    },
    Entry: { fields: { body: "Body", signature: "b64" } },
    Wrap: { fields: { suite: "u32", enc: "bytes", sealed: "bytes" } },
    Sender: { fields: { wrap: "Wrap", signer: "b32", writer: "b16", signature: "b64" } },
    Header: { fields: { suite: "u32", generation: "u32" } },
    Named: { fields: { sender: "b8", nonce: "b12" } },
  },
};
