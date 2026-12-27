import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";

/** {@link Wire} */
export const READ_DECLARATION = {
  roots: ["Read", "ReadAnswer"],
  types: {
    Read: { fields: { contract: "str", scoped: "Row[]?", named: "Named?" } },
    Row: { fields: { table: "str", rowId: "str" } },
    Version: { fields: { counter: "f64", nonce: "str" } },
    NamedRow: { fields: { version: "Version?", digest: "str" } },
    NamedText: {
      fields: {
        table: "str",
        rowId: "str",
        name: "str",
        version: "Version?",
        adopted: "true?",
        row: "NamedRow?",
      },
    },
    Named: { fields: { writer: "str?", members: "str[]", texts: "NamedText[]" } },
    Withheld: { values: ["scan", "unique", "both"] },
    RowAt: {
      fields: {
        path: "str",
        table: "str",
        keys: "str[]?",
        embedded: "value?",
        units: "bytes?",
        refs: "bytes?",
        lineage: "str?",
      },
    },
    Served: { fields: { url: "str", seal: "value" } },
    PageFileBody: {
      fields: {
        sha256: "str",
        size: "f64",
        contentType: "str?",
        creationTime: "f64?",
        served: "Served?",
      },
    },
    PageFile: { fields: { storageId: "str", file: "PageFileBody|null" } },
    Stand: { fields: { cursor: "str", at: "str" } },
    ReadAnswer: {
      tag: "kind",
      variants: {
        result: {
          text: "str",
          withheld: "Withheld?",
          rows: "RowAt[][]?",
          files: "PageFile[]?",
          texts: "value[][]?",
          stand: "Stand[]?",
        },
        refused: {
          refused: "str",
          code: "str?",
          refusal: "str?",
          data: "str?",
        },
        withheld: { withheld: "str", code: "str", refusal: "str?" },
      },
    },
  },
} as const;
