import { expect, test } from "vitest";

import {
  EMBEDDED_ERROR_CODES,
  EmbeddedError,
  EmbeddedHostedWriteIndeterminateError,
  hostedFailure,
  IndeterminateMutationError,
  MutationRejectedError,
  remoteClosed,
  remoteDeploymentMismatch,
  StoreEndedError,
  storeReopen,
  storageError,
} from "../../src/lib/error";
import { deserializeError, serializeError } from "../../src/browser/protocol";
import { TOKEN_CODES } from "../../src/merge/refusal";
import { Failure } from "../../src/runtime/failure";
import { connectionError } from "../../src/runtime/connection";
import { Reader } from "../../src/storage/reader";
import { Writer } from "../../src/storage/writer";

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

test("a store's admission refusal surfaces with the deployment's typed refusal", () => {
  const refused = storageError(
    new Error("[convex-embedded:EMBEDDED_INADMISSIBLE] merge admission refused limitExceeded"),
  );
  expect(refused).toBeInstanceOf(EmbeddedError);
  expect(refused).toMatchObject({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" });
  const unknown = new Error("[convex-embedded:EMBEDDED_INADMISSIBLE] merge admission refused ???");
  // A marker naming no law is still the typed code, never an untyped error.
  expect(storageError(unknown)).toMatchObject({ code: "EMBEDDED_INADMISSIBLE", cause: unknown });
});

test("a refused token is an invalid argument carrying its typed refusal across every boundary", () => {
  for (const refusal of TOKEN_CODES) {
    const refused = storageError(
      new Error(
        `[convex-embedded:EMBEDDED_INVALID_ARGUMENT] invalid argument: token refused ${refusal}`,
      ),
    );
    expect(refused).toMatchObject({ code: "EMBEDDED_INVALID_ARGUMENT", refusal });
    expect(deserializeError(serializeError(refused))).toMatchObject({
      code: "EMBEDDED_INVALID_ARGUMENT",
      refusal,
    });
    const hosted = hostedFailure(refused as EmbeddedError);
    expect(hosted.data).toMatchObject({ code: "EMBEDDED_INVALID_ARGUMENT", refusal });
    expect(Failure.decode(Failure.encode(refused))).toMatchObject({
      code: "EMBEDDED_INVALID_ARGUMENT",
      refusal,
    });
  }
  // A token code never makes an admission verdict, nor an admission code a token refusal.
  expect(
    storageError(new Error("[convex-embedded:EMBEDDED_INADMISSIBLE] token refused scopeMismatch")),
  ).toMatchObject({ refusal: undefined });
  expect(
    storageError(
      new Error(
        "[convex-embedded:EMBEDDED_INVALID_ARGUMENT] merge admission refused limitExceeded",
      ),
    ),
  ).toMatchObject({ refusal: undefined });
});

test("recognizes only the typed remote commit uncertainty category", () => {
  expect(storeReopen(new IndeterminateMutationError())).toBe(true);
  // Only an error the binding boundary decoded carries a code; its text is never read again.
  expect(
    storeReopen(new Error("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] commit failed")),
  ).toBe(false);
  expect(storeReopen(new Error("commit outcome is indeterminate"))).toBe(false);
  expect(
    storeReopen(new Error("server rejected: [convex-embedded:EMBEDDED_COMMIT_INDETERMINATE]")),
  ).toBe(false);
  expect(storeReopen(new EmbeddedError("EMBEDDED_STORAGE"))).toBe(false);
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

test("an ended store instance is its own code across the binding and worker boundaries", () => {
  const cause = new Error("[convex-embedded:EMBEDDED_STORE_ENDED] the store instance ended");
  const error = storageError(cause);
  expect(error).toBeInstanceOf(StoreEndedError);
  expect(error).not.toBeInstanceOf(IndeterminateMutationError);
  expect(error.cause).toBe(cause);
  const roundtrip = deserializeError(serializeError(error));
  expect(roundtrip).toBeInstanceOf(StoreEndedError);
  expect(roundtrip).toMatchObject({
    code: "EMBEDDED_STORE_ENDED",
    name: "ConvexEmbeddedStoreEndedError",
    message: cause.message,
  });
  expect(connectionError(cause, "EMBEDDED_RUNTIME").code).toBe("EMBEDDED_STORE_ENDED");
});

test("both a doubtful commit and an ended store ask the owner to reopen", () => {
  expect(storeReopen(new StoreEndedError())).toBe(true);
  expect(storeReopen(storageError(new Error("[convex-embedded:EMBEDDED_STORE_ENDED] ended")))).toBe(
    true,
  );
  expect(storeReopen(new Error("[convex-embedded:EMBEDDED_STORE_ENDED] ended"))).toBe(false);
  expect(storeReopen(new Error("read failed: [convex-embedded:EMBEDDED_STORE_ENDED]"))).toBe(false);
  expect(storeReopen(new EmbeddedError("EMBEDDED_DESYNC"))).toBe(false);
});

test("every failure a binding call answers crosses as a typed error", () => {
  const reply = (message: string) => () =>
    Reader.reply(Writer.failure(new Error(message)), () => undefined);
  expect(reply("invalid merge read request")).toThrow(
    expect.objectContaining({ code: "EMBEDDED_STORAGE", name: "ConvexEmbeddedError" }),
  );
  expect(
    reply("[convex-embedded:EMBEDDED_INADMISSIBLE] merge admission refused targetNotLive"),
  ).toThrow(expect.objectContaining({ code: "EMBEDDED_INADMISSIBLE", refusal: "targetNotLive" }));
  expect(reply("[convex-embedded:EMBEDDED_STORE_ENDED] ended")).toThrow(StoreEndedError);
});

test("a settled rejection and an indeterminate hosted write carry their typed codes", () => {
  const rejected = new MutationRejectedError("m1", "EMBEDDED_REPLAY_RECLAIMED");
  expect(rejected).toBeInstanceOf(EmbeddedError);
  expect(rejected).toMatchObject({
    code: "EMBEDDED_REPLAY_RECLAIMED",
    name: "ConvexEmbeddedMutationRejectedError",
  });
  expect(new MutationRejectedError("m2", "application text")).toMatchObject({
    code: "EMBEDDED_REJECTED",
  });
  const inadmissible = new MutationRejectedError("m3", "EMBEDDED_INADMISSIBLE:limitExceeded");
  expect(inadmissible).toMatchObject({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" });
  expect(
    new MutationRejectedError("m4", "EMBEDDED_REPLAY_RECLAIMED:limitExceeded").refusal,
  ).toBeUndefined();
  const hosted = new EmbeddedHostedWriteIndeterminateError("no answer");
  expect(hosted).toBeInstanceOf(EmbeddedError);
  expect(hosted).toMatchObject({ code: "EMBEDDED_HOSTED_INDETERMINATE", message: "no answer" });
  for (const code of [rejected.code, hosted.code])
    expect(EMBEDDED_ERROR_CODES).toHaveProperty(code);
});

test("a remote closed, or a deployment of another contract, is named by its code alone", () => {
  expect(remoteClosed(new EmbeddedError("EMBEDDED_CLOSED", "closed"))).toBe(true);
  expect(remoteClosed(new EmbeddedError("EMBEDDED_REPLICATION", "EMBEDDED_CLOSED"))).toBe(false);
  expect(
    remoteClosed(new Error("[convex-embedded:EMBEDDED_CLOSED] remote command channel closed")),
  ).toBe(false);
  expect(remoteDeploymentMismatch(new EmbeddedError("EMBEDDED_PROTOCOL_MISMATCH", "other"))).toBe(
    true,
  );
  expect(remoteDeploymentMismatch(new Error("remote deployment mismatch: other"))).toBe(false);
});
