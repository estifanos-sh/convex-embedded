import { expect, test } from "vitest";

import {
  EmbeddedError,
  IndeterminateMutationError,
  remoteCommitIndeterminate,
  storageError,
} from "../../src/lib/error";
import { deserializeError, serializeError } from "../../src/browser/protocol";
import { connectionError } from "../../src/runtime/connection";

test("preserves typed embedded codes across the browser worker boundary", () => {
  const source = new EmbeddedError(
    "EMBEDDED_STORAGE",
    "[convex-embedded:EMBEDDED_STORAGE] preserved",
  );
  const roundtrip = deserializeError(serializeError(source));
  expect(roundtrip).toBeInstanceOf(EmbeddedError);
  expect(roundtrip).toMatchObject({ code: "EMBEDDED_STORAGE", message: source.message });
});

test("preserves indeterminate commit outcomes across the binding and worker boundaries", () => {
  const cause = new Error(
    "[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] write completion failed",
  );
  const error = storageError(cause);
  expect(error).toBeInstanceOf(IndeterminateMutationError);
  expect(error.cause).toBe(cause);
  const roundtrip = deserializeError(serializeError(error));
  expect(roundtrip).toBeInstanceOf(IndeterminateMutationError);
  expect(roundtrip).toMatchObject({
    code: "EMBEDDED_COMMIT_INDETERMINATE",
    name: "ConvexEmbeddedMutationIndeterminateError",
    message: cause.message,
  });
});

test("does not infer indeterminate outcomes from diagnostic text or ordinary storage failures", () => {
  const rejected = new Error("write completion failed; commit outcome is indeterminate");
  expect(storageError(rejected)).toBe(rejected);
  expect(storageError(new Error("[convex-embedded:EMBEDDED_STORAGE] write refused"))).toMatchObject(
    {
      code: "EMBEDDED_STORAGE",
      name: "ConvexEmbeddedError",
    },
  );
});

test("recognizes only the typed remote commit uncertainty category", () => {
  expect(remoteCommitIndeterminate(new IndeterminateMutationError())).toBe(true);
  expect(
    remoteCommitIndeterminate(
      new Error("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] commit failed"),
    ),
  ).toBe(true);
  expect(remoteCommitIndeterminate(new Error("commit outcome is indeterminate"))).toBe(false);
  expect(
    remoteCommitIndeterminate(
      new Error("server rejected: [convex-embedded:EMBEDDED_COMMIT_INDETERMINATE]"),
    ),
  ).toBe(false);
  expect(remoteCommitIndeterminate(new EmbeddedError("EMBEDDED_STORAGE"))).toBe(false);
});

test("connection frames do not promote diagnostic suffixes into terminal codes", () => {
  expect(
    connectionError(
      new Error("server rejected: [convex-embedded:EMBEDDED_COMMIT_INDETERMINATE]"),
      "EMBEDDED_REPLICATION",
    ).code,
  ).toBe("EMBEDDED_REPLICATION");
  expect(
    connectionError(
      new Error("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] commit failed"),
      "EMBEDDED_REPLICATION",
    ).code,
  ).toBe("EMBEDDED_COMMIT_INDETERMINATE");
});
