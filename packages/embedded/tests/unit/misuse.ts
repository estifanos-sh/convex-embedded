import { UNSCOPED_LINEAGE } from "../../src/merge/frame";
import { expect, test } from "vitest";

import { EmbeddedError } from "../../src/lib/error";
import { Clock } from "../../src/merge/clock";
import { Plan } from "../../src/merge/plan";
import { Failure } from "../../src/runtime/failure";
import { Runnable } from "../../src/runtime/registry";

const coded = (code: string) => expect.objectContaining({ code });

test("a plan argument the author cannot use is an invalid argument", () => {
  const plan = new Plan<"text">("text");
  expect(() =>
    plan.group.text.insert({ target: plan.group.root, at: { type: "start" }, text: "" }),
  ).toThrow(coded("EMBEDDED_INVALID_ARGUMENT"));
});

test("a stored clock that breaks the engine's shape is an invariant", () => {
  const bytes = new TextEncoder().encode(JSON.stringify({ epoch: 1 })).buffer;
  expect(() => Clock.decode(bytes, UNSCOPED_LINEAGE, [])).toThrow(coded("EMBEDDED_INVARIANT"));
});

test("a registration without placement metadata is a definition error", () => {
  const registered = Object.assign(() => undefined, {
    isMutation: true,
    _handler: () => undefined,
  });
  expect(() => Runnable.decode(registered)).toThrow(coded("EMBEDDED_DEFINITION"));
});

test("a recorded typed failure answers its retry with its code", () => {
  const replayed = Failure.decode(
    Failure.encode(new EmbeddedError("EMBEDDED_INVALID_ARGUMENT", "bad input")),
  );
  expect(replayed).toEqual(coded("EMBEDDED_INVALID_ARGUMENT"));
  expect(Failure.decode("mutation failed: x")).toEqual(coded("EMBEDDED_RUNTIME"));
});
