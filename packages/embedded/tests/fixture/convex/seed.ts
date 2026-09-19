import type { RegisteredMutation } from "convex/server";
import { v } from "convex/values";

import { components } from "./_generated/api";
import { remote } from "./embedded";
import { CURRENT_WIRE_CONTRACT_ID } from "../../../src/contract/wire";
import type { commit as protocolCommit } from "../../../src/component/protocol";

type MutationArgs<T> = T extends RegisteredMutation<any, infer Args, any> ? Args : never;
type CommitRequest = MutationArgs<typeof protocolCommit>["request"];

function commitRequest(request: CommitRequest): CommitRequest {
  return request;
}

const revisionValidator = v.union(
  v.object({
    content: v.literal("value"),
    table: v.string(),
    rowId: v.string(),
    value: v.any(),
  }),
  v.object({ content: v.literal("deleted"), table: v.string(), rowId: v.string() }),
);

export const commit = remote.mutation({
  args: {
    identityKey: v.string(),
    replicaId: v.string(),
    commitSeq: v.int64(),
    consumedSeq: v.int64(),
    mutationId: v.string(),
    outcome: v.union(
      v.literal("applied"),
      v.literal("conflict"),
      v.literal("rejected"),
      v.literal("rebase"),
    ),
    files: v.array(v.object({ storageId: v.string(), delta: v.number() })),
    revisions: v.array(revisionValidator),
  },
  returns: v.any(),
  handler: async (ctx, args) => {
    const common = {
      mutationId: args.mutationId,
      inserts: [],
      schedules: [],
      uploads: [],
      revisions: [],
    };
    const identity = {
      identity: args.identityKey,
      replicaId: args.replicaId,
      commitSeq: args.commitSeq,
      consumedSeq: args.consumedSeq,
      replayId: args.mutationId,
      fingerprint: args.mutationId,
      logicalFingerprint: args.mutationId,
      tokenHash: `token:${args.mutationId}`,
      runtime: {
        schemaHash: "fixture",
        moduleGraphHash: "fixture",
        contractId: CURRENT_WIRE_CONTRACT_ID,
      },
    };
    if (args.outcome === "applied") {
      return await ctx.runMutation(components.embedded.protocol.commit as any, {
        request: commitRequest({
          ...identity,
          kind: "apply",
          verification: { kind: "ready", witnesses: [] },
          settlement: { ...common, outcome: args.outcome, result: null },
          changes: [],
          merge: [],
          files: args.files,
        }),
      });
    }
    if (args.files.length > 0) {
      await ctx.runMutation(components.embedded.protocol.commit as any, {
        request: commitRequest({
          ...identity,
          replayId: `${args.mutationId}:files`,
          fingerprint: `${args.mutationId}:files`,
          logicalFingerprint: `${args.mutationId}:files`,
          tokenHash: `token:${args.mutationId}:files`,
          commitSeq: args.commitSeq + 1n,
          kind: "apply",
          verification: { kind: "ready", witnesses: [] },
          settlement: {
            ...common,
            mutationId: `${args.mutationId}:files`,
            outcome: "applied",
            result: null,
          },
          changes: [],
          merge: [],
          files: args.files,
        }),
      });
    }
    const settlement =
      args.outcome === "conflict"
        ? { ...common, outcome: args.outcome, error: { code: "EMBEDDED_CONFLICT" as const } }
        : args.outcome === "rebase"
          ? { ...common, outcome: args.outcome, error: { code: "EMBEDDED_REBASE" as const } }
          : { ...common, outcome: args.outcome, error: { code: "EMBEDDED_REJECTED" as const } };
    return await ctx.runMutation(components.embedded.protocol.commit as any, {
      request: commitRequest({
        ...identity,
        kind: "failure",
        settlement,
        changes: [],
        revisions: args.revisions,
      }),
    });
  },
});
