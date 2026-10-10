/**
 * A collaborative edit's plan: the commands a mutation's diff of one field stages, which the
 * device store and the deployment each compile into the group the edit authors. `tool contract`
 * evaluates this declaration in the type language of `BINDING_DECLARATION` and generates both
 * languages' types and binary codecs from it (`crates/storage/src/field/commands.rs` and
 * `src/merge/commands.ts`), and folds it into the `wire`, `storage` and `mobile` identities.
 *
 * A command's slot is its place in `commands`; a `slot` reference names an earlier command's.
 */
export const PLAN_DECLARATION = {
  root: "Commands",
  types: {
    Token: { fields: { bytes: "bytes", key: "str" } },
    Kind: { values: ["cell", "count", "set", "map", "sequence", "text", "tree"] },
    Output: { values: ["container", "operation", "element", "node", "position"] },
    Target: {
      tag: "type",
      variants: {
        root: {},
        slot: { slot: "u32" },
        external: { token: "Token" },
      },
    },
    Reference: {
      tag: "type",
      variants: {
        external: { token: "Token" },
        slot: { slot: "u32", output: "Output" },
        scalar: { slot: "u32", offset: "u32" },
        externalScalar: { operation: "Token", offset: "u32" },
      },
    },
    Anchor: {
      tag: "type",
      variants: {
        start: {},
        end: {},
        before: { ref: "Reference" },
        after: { ref: "Reference" },
      },
    },
    Run: { fields: { ref: "Reference", count: "u32" } },
    Boundary: { values: ["fixed", "expand"] },
    Affinity: { fields: { start: "Boundary", end: "Boundary" } },
    Item: {
      tag: "type",
      variants: {
        null: {},
        boolean: { value: "bool" },
        string: { value: "str" },
        integer: { value: "bigint" },
        float: { value: "f64" },
        bytes: { value: "bytes" },
        container: { kind: "Kind", ref: "Reference" },
        array: { items: "Item[]" },
        object: { entries: "Entry[]" },
      },
    },
    Entry: { fields: { key: "str", value: "Item" } },
    Command: {
      tag: "type",
      variants: {
        containerCreate: { kind: "Kind" },
        cellAssign: { target: "Target", value: "Item" },
        /** A signed magnitude: a descriptor byte of sign and length, then the bytes. */
        countAdd: { target: "Target", delta: "bytes" },
        setAdd: { target: "Target", value: "Item" },
        setRetract: { target: "Target", value: "Item" },
        mapAssign: { target: "Target", key: "str", value: "Item" },
        mapRetract: { target: "Target", key: "str" },
        textInsert: { target: "Target", anchor: "Anchor", text: "str" },
        textRetract: { target: "Target", scalars: "Run[]" },
        textMarkAssign: {
          target: "Target",
          scalars: "Run[]",
          key: "str",
          value: "Item",
          affinity: "Affinity",
        },
        textMarkRetract: { target: "Target", scalars: "Run[]", key: "str", affinity: "Affinity" },
        sequenceInsert: { target: "Target", anchor: "Anchor", value: "Item" },
        sequenceMove: { target: "Target", element: "Reference", anchor: "Anchor" },
        sequenceRetract: { target: "Target", element: "Reference" },
        treeInsert: { target: "Target", parent: "Reference?", anchor: "Anchor", value: "Item" },
        treeMove: { target: "Target", node: "Reference", parent: "Reference?", anchor: "Anchor" },
        treeRetract: { target: "Target", node: "Reference" },
      },
    },
    Commands: { fields: { commands: "Command[]" } },
  },
} as const;
