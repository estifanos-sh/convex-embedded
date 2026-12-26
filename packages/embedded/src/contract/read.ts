import type { Wire } from "../../../../docs/spec/sync/contracts.yaml";

/** {@link Wire} */
export const READ_DECLARATION = {
  roots: ["Read", "Answer"],
  types: {
    Read: { fields: { contract: "str", print: "bytes?" } },
    Covered: { values: ["returned", "unreturned"] },
    Answer: {
      tag: "kind",
      variants: {
        result: { text: "str[]", reads: "Covered" },
        unchanged: {},
      },
    },
  },
} as const;
