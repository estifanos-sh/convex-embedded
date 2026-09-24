import { readFileSync } from "node:fs";

import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { Frame } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";

/**
 * The host judges each requirement case of `protocol/merge/requirement/admission.json` as the
 * device does: `crates/merge/tests/requirement_admission.rs` authors the corpus and holds the Rust
 * verdicts to it.
 */
const corpus: {
  cases: {
    name: string;
    kind: "doc" | "set" | "text";
    history: string[];
    candidate: string;
    expected: "placed" | "requirementNotHeld";
  }[];
} = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/merge/requirement/admission.json", import.meta.url),
    "utf8",
  ),
);

describe("protocol/merge/requirement/admission", () => {
  for (const { name, kind, history, candidate, expected } of corpus.cases) {
    test(name, () => {
      const engine = new FieldEngine(0n);
      for (const frame of history) engine.replay(unhex(frame).slice().buffer);
      const judged = engine.admit(kind, [Frame.decode(unhex(candidate))]);
      if (expected === "placed") expect(judged).toHaveProperty("placed");
      else expect(judged).toEqual({ refused: expected });
    });
  }
});
