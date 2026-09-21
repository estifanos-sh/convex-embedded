import { v } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";

export const mergeKindValidator = v.union(
  v.literal("text"),
  v.literal("count"),
  v.literal("doc"),
  v.literal("set"),
);

export const deleteResultValidator = v.object({ deleted: v.number(), isDone: v.boolean() });

const compactionValidator = v.union(
  v.object({ state: v.literal("pending") }),
  v.object({ state: v.literal("complete"), bytes: v.number() }),
  v.object({ state: v.literal("failed"), failure: v.string() }),
);

export const mergeValueValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  epoch: v.number(),
  detached: v.boolean(),
  compaction: v.optional(compactionValidator),
});

const settlementInputFields = {
  mutationId: v.string(),
  inserts: v.array(
    v.object({
      ordinal: v.number(),
      table: v.string(),
      id: v.string(),
    }),
  ),
  schedules: v.array(v.object({ ordinal: v.number(), id: v.string() })),
  uploads: v.array(v.object({ ordinal: v.number(), url: v.string() })),
  revisions: v.array(
    v.object({
      table: v.string(),
      rowId: v.string(),
      revId: v.string(),
    }),
  ),
};

export const appliedSettlementInputValidator = v.object({
  ...settlementInputFields,
  outcome: v.literal("applied"),
  result: v.any(),
});

const conflictSettlementErrorValidator = v.object({
  code: v.literal("EMBEDDED_CONFLICT"),
  reason: v.optional(v.string()),
});
const rejectedSettlementErrorValidator = v.object({
  code: v.union(v.literal("EMBEDDED_REJECTED"), v.literal("EMBEDDED_DIVERGENCE")),
  /** Bounded diagnostic text; the durable disposition is the code alone. */
  reason: v.optional(v.string()),
});
const rebaseSettlementErrorValidator = v.object({ code: v.literal("EMBEDDED_REBASE") });

export const failureSettlementInputValidator = v.union(
  v.object({
    ...settlementInputFields,
    outcome: v.literal("conflict"),
    error: conflictSettlementErrorValidator,
  }),
  v.object({
    ...settlementInputFields,
    outcome: v.literal("rejected"),
    error: rejectedSettlementErrorValidator,
  }),
  v.object({
    ...settlementInputFields,
    outcome: v.literal("rebase"),
    error: rebaseSettlementErrorValidator,
  }),
);

export const settlementFields = {
  ...settlementInputFields,
  merge: v.array(
    v.object({
      effectId: v.string(),
      table: v.string(),
      rowId: v.string(),
      field: v.string(),
      kind: mergeKindValidator,
      hash: v.string(),
    }),
  ),
  authoritative: v.array(
    v.union(
      v.object({
        op: v.literal("put"),
        table: v.string(),
        rowId: v.string(),
        fields: v.any(),
        plainHash: v.string(),
      }),
      v.object({
        op: v.literal("del"),
        table: v.string(),
        rowId: v.string(),
        plainHash: v.string(),
      }),
    ),
  ),
};

export const settlementValidator = v.union(
  v.object({ ...settlementFields, outcome: v.literal("applied"), result: v.any() }),
  v.object({
    ...settlementFields,
    outcome: v.literal("conflict"),
    error: conflictSettlementErrorValidator,
  }),
  v.object({
    ...settlementFields,
    outcome: v.literal("rejected"),
    error: rejectedSettlementErrorValidator,
  }),
  v.object({
    ...settlementFields,
    outcome: v.literal("rebase"),
    error: rebaseSettlementErrorValidator,
  }),
);

export function authoritativeChange(
  change:
    | { op: "put"; table: string; rowId: string; fields: unknown; contentHash: string }
    | { op: "del"; table: string; rowId: string; contentHash: string },
) {
  return change.op === "put"
    ? {
        op: change.op,
        table: change.table,
        rowId: change.rowId,
        fields: change.fields,
        plainHash: change.contentHash,
      }
    : {
        op: change.op,
        table: change.table,
        rowId: change.rowId,
        plainHash: change.contentHash,
      };
}

export const rowInputValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  mergeFields: v.array(v.string()),
  disclosedFields: v.optional(v.array(v.string())),
});

export const changeInputValidator = v.union(
  v.object({
    op: v.literal("put"),
    table: v.string(),
    rowId: v.string(),
    fields: v.any(),
    contentHash: v.string(),
  }),
  v.object({
    op: v.literal("del"),
    table: v.string(),
    rowId: v.string(),
    contentHash: v.string(),
  }),
);

export const pullChangeValidator = v.union(
  v.object({
    op: v.literal("put"),
    plainHash: v.string(),
    table: v.string(),
    rowId: v.string(),
    fields: v.any(),
  }),
  v.object({
    op: v.literal("del"),
    plainHash: v.string(),
    table: v.string(),
    rowId: v.string(),
  }),
);

export const resultRowValidator = v.object({
  path: v.string(),
  table: v.string(),
  rowId: v.string(),
});

export const mergeCheckpointManifestValidator = v.object({
  id: v.string(),
  epoch: v.number(),
  bytes: v.number(),
  hash: v.string(),
  throughCursor: v.optional(v.string()),
});

/**
 * The newest applied effects of a field, carried with the pull result so a replica that is only
 * this far behind needs no history round trip. `after` is the cursor the window follows; `null`
 * when the window starts at the field's first effect.
 */
export const pullRecentValidator = v.object({
  after: v.union(v.string(), v.null()),
  effects: v.array(
    v.object({ effectId: v.string(), cursor: v.string(), bytes: v.bytes(), hash: v.string() }),
  ),
});

/**
 * A field's manifest as a pull carries it. A `lazy` entry is a field the query did not disclose:
 * it names the field's epoch and kind so a replica can hold the field, and carries neither its
 * checkpoint, its live cursor, nor its recent effects — a subscription that discloses the field
 * brings those.
 */
export const pullMergeValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  epoch: v.number(),
  lazy: v.optional(v.literal(true)),
  checkpoint: v.optional(mergeCheckpointManifestValidator),
  latestCursor: v.optional(v.string()),
  recent: v.optional(pullRecentValidator),
});

const mergeIntentValidator = v.union(
  v.object({
    op: v.literal("splice"),
    index: v.number(),
    delete: v.number(),
    insert: v.string(),
    seed: v.optional(v.string()),
  }),
  v.object({ op: v.literal("add"), delta: v.number(), seed: v.optional(v.string()) }),
  v.object({
    op: v.union(v.literal("add"), v.literal("delete")),
    value: v.any(),
    seed: v.optional(v.string()),
  }),
  v.object({ op: v.literal("merge"), updateHash: v.string() }),
  v.object({ op: v.literal("initialize"), value: v.any() }),
);

export const mergeEffectValidator = v.object({
  effectId: v.string(),
  actorId: v.string(),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  payload: v.bytes(),
  hash: v.string(),
  intent: mergeIntentValidator,
});

export const revisionCheckpointValidator = v.object({
  ordinal: v.number(),
  operation: v.union(v.literal("create"), v.literal("retain")),
  table: v.string(),
  rowId: v.string(),
  snapshots: v.array(
    v.object({
      field: v.string(),
      kind: mergeKindValidator,
      bytes: v.bytes(),
      hash: v.string(),
    }),
  ),
});

export const revisionInputValidator = v.union(
  v.object({
    content: v.literal("value"),
    table: v.string(),
    rowId: v.string(),
    value: v.any(),
  }),
  v.object({
    content: v.literal("deleted"),
    table: v.string(),
    rowId: v.string(),
  }),
);

export function revisionKey(createdAt: number, revId: string): string {
  return `${String(Math.trunc(createdAt)).padStart(16, "0")}:${revId}`;
}

export const fileInputValidator = v.object({
  storageId: v.string(),
  delta: v.number(),
});

export const insertRefValidator = v.object({
  mutationId: v.string(),
  ordinal: v.number(),
  table: v.string(),
});

export const readBoundValidator = v.object({
  field: v.string(),
  value: v.any(),
  inclusive: v.boolean(),
  commitTs: v.optional(v.literal(true)),
});

export const pointReadWitnessValidator = v.object({
  kind: v.literal("point"),
  table: v.string(),
  rowId: v.string(),
  plainHash: v.string(),
  merge: v.array(
    v.object({
      field: v.string(),
      epoch: v.number(),
      cursor: v.optional(v.string()),
    }),
  ),
});

export const runtimeValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
});

const witnessValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  epoch: v.number(),
  cursor: v.optional(v.string()),
  genesis: v.boolean(),
});

const correctionTargetValidator = v.object({ table: v.string(), rowId: v.string() });

const verificationValidator = v.union(
  v.object({ kind: v.literal("ready"), witnesses: v.array(witnessValidator) }),
  v.object({
    kind: v.literal("conflict"),
    targets: v.array(correctionTargetValidator),
    reason: v.optional(v.string()),
  }),
  v.object({ kind: v.literal("unsupported") }),
);

const commitFields = {
  replicaId: v.string(),
  commitSeq: v.int64(),
  consumedSeq: v.int64(),
  replayId: v.string(),
  fingerprint: v.string(),
  logicalFingerprint: v.string(),
  runtime: runtimeValidator,
  identity: v.optional(v.string()),
  /** The request this push arrived on; a later push on the same request must carry the same mutation. */
  tokenHash: v.string(),
};

export const commitRequestValidator = v.union(
  v.object({
    ...commitFields,
    kind: v.literal("apply"),
    verification: verificationValidator,
    settlement: appliedSettlementInputValidator,
    changes: v.array(changeInputValidator),
    merge: v.array(mergeEffectValidator),
    files: v.array(fileInputValidator),
  }),
  v.object({
    ...commitFields,
    kind: v.literal("failure"),
    settlement: failureSettlementInputValidator,
    changes: v.array(changeInputValidator),
    revisions: v.array(revisionInputValidator),
  }),
);
