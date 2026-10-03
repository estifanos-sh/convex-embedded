import { v, type PropertyValidators } from "convex/values";

import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { ADMISSION_CODES } from "../merge/refusal";

const [firstAdmissionCode, ...otherAdmissionCodes] = ADMISSION_CODES;
const admissionCodeValidator = v.union(
  v.literal(firstAdmissionCode),
  ...otherAdmissionCodes.map((code) => v.literal(code)),
);

export const mergeKindValidator = v.union(
  v.literal("text"),
  v.literal("count"),
  v.literal("doc"),
  v.literal("set"),
);

/** One authoritative row as a pull, a commit, and a settlement all carry it. */
export const changeValidator = v.union(
  v.object({
    op: v.literal("put"),
    table: v.string(),
    rowId: v.string(),
    fields: v.any(),
    plainHash: v.string(),
    /** The id the replica that inserted the row minted for it, which a pulling replica adopts. */
    lineage: v.optional(v.string()),
  }),
  v.object({ op: v.literal("del"), table: v.string(), rowId: v.string(), plainHash: v.string() }),
);

export const rowInputValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  mergeFields: v.array(v.string()),
  /** The kind of each `mergeFields` entry, in order, so a field with no history still names one. */
  mergeKinds: v.array(mergeKindValidator),
  disclosedFields: v.array(v.string()).optional(),
});

export const snapshotValidator = v.object({
  field: v.string(),
  kind: mergeKindValidator,
  bytes: v.bytes(),
  hash: v.string(),
});

export const effectWireValidator = v.object({
  effectId: v.string(),
  cursor: v.string(),
  bytes: v.bytes(),
  hash: v.string(),
});

export const mergeCheckpointManifestValidator = v.object({
  id: v.string(),
  epoch: v.number(),
  bytes: v.number(),
  hash: v.string(),
  throughCursor: v.string().optional(),
});

/**
 * A field's manifest as a pull carries it. `lineage` is the field's canonical lineage key: the
 * key the deployment recorded first, which every replica scopes the field's identities by. A
 * `lazy` entry is a field the query did not disclose: epoch, kind, and lineage alone, so a
 * replica can hold the field. `recent` is the newest applied effects,
 * so a replica only that far behind needs no history round trip; `after` is the cursor it follows.
 */
export const pullMergeValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  epoch: v.number(),
  lineage: v.string(),
  lazy: v.literal(true).optional(),
  checkpoint: mergeCheckpointManifestValidator.optional(),
  latestCursor: v.string().optional(),
  recent: v
    .object({ after: v.union(v.string(), v.null()), effects: v.array(effectWireValidator) })
    .optional(),
});

export const mergeEffectValidator = v.object({
  effectId: v.string(),
  actorId: v.string(),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  payload: v.bytes(),
  hash: v.string(),
  intent: v.union(
    v.object({ op: v.literal("merge"), updateHash: v.string() }),
    v.object({ op: v.literal("initialize"), value: v.any() }),
  ),
});

/** One field a mutation no device ran edits or reads. */
export const writerRequestValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
});

/** The group a field's hosted writer authors next, and the scope its identities name. */
export const writerValidator = v.object({
  group: v.bytes(),
  lineage: v.bytes(),
  epoch: v.number(),
});

/**
 * The edits a mutation no device ran made to one field: the plan the diff of its patched value
 * compiled into, and the group `writer` named for it. It names no actor, counter, or context; the
 * component authors it as the field's hosted writer.
 */
export const editRequestValidator = v.object({
  ...writerRequestValidator.fields,
  plan: v.string(),
  group: v.bytes(),
});

/**
 * A mutation's edits to one field so far, which its later reads see: a hosted plan the writer
 * authors next, or the first `operations` of the group a device carried.
 */
export const previewRequestValidator = v.object({
  ...writerRequestValidator.fields,
  source: v.union(
    v.object({ plan: v.string(), group: v.bytes() }),
    v.object({ update: v.bytes(), operations: v.number() }),
  ),
});

/** The group a hosted edit authored, for the schema only the application holds. */
export const editedValidator = v.object({ update: v.bytes() });

/** A text container of a field (`null` for its root) and the index a read locates in it. */
export const locateRequestValidator = v.object({
  ...writerRequestValidator.fields,
  container: v.union(v.null(), v.object({ bytes: v.bytes(), key: v.string() })),
  index: v.number(),
});

/** A carried group's base: the field at its context, and the scalar at each index asked. */
export const cutRequestValidator = v.object({
  ...writerRequestValidator.fields,
  update: v.optional(v.bytes()),
  indexes: v.array(v.number()),
  shape: v.optional(v.any()),
});

export const cutValidator = v.object({
  value: v.any(),
  scalars: v.array(v.union(v.bytes(), v.null())),
  structure: v.optional(
    v.object({ table: v.any(), placements: v.any(), epoch: v.number(), lineage: v.bytes() }),
  ),
  /** The group's context predates the checkpoint: `value` is the field as it stands. */
  stale: v.optional(v.boolean()),
});

/** The scalar a text renders at an index, and its value. */
export const locatedValidator = v.object({ scalar: v.bytes(), value: v.string() });

/** The arena a checkpoint names: its build and the digest of each tree, or the finding that dropped it. */
export const arenaValidator = v.union(
  v.object({
    build: v.string(),
    groups: v.string(),
    values: v.string().optional(),
    causal: v.string(),
    count: v.number(),
  }),
  v.object({ finding: v.string() }),
);

export const retentionReasonValidator = v.union(
  v.literal("restore"),
  v.literal("export"),
  v.literal("read"),
);

/** What one collection pass deleted, whether the field has more to collect, and what held it back. */
export const collectedValidator = v.object({
  deleted: v.number(),
  isDone: v.boolean(),
  /** The checkpoints this call deleted: the read tokens it invalidated, in epoch then cursor order. */
  invalidated: v.array(v.id("checkpoints")),
  held: v.array(
    v.object({
      epoch: v.number(),
      reason: retentionReasonValidator,
      checkpointId: v.id("checkpoints").optional(),
    }),
  ),
});

/** What one orphan sweep deleted, and where the next call resumes; `null` starts a sweep. */
export const sweptValidator = v.object({
  deleted: v.number(),
  isDone: v.boolean(),
  cursor: v.union(v.string(), v.null()),
});

export const runtimeValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.literal(CURRENT_WIRE_CONTRACT_ID),
});

/** The four ways a mutation settles, each over the same fields; a rebase never reaches the ledger. */
function settlement<Fields extends PropertyValidators>(fields: Fields) {
  return v.union(
    v.object({ ...fields, outcome: v.literal("applied"), result: v.any() }),
    v.object({
      ...fields,
      outcome: v.literal("conflict"),
      error: v.object({ code: v.literal("EMBEDDED_CONFLICT"), reason: v.string().optional() }),
    }),
    v.object({
      ...fields,
      outcome: v.literal("rejected"),
      error: v.union(
        v.object({
          code: v.union(v.literal("EMBEDDED_REJECTED"), v.literal("EMBEDDED_DIVERGENCE")),
          /** Bounded diagnostic text; the durable disposition is the code alone. */
          reason: v.string().optional(),
        }),
        v.object({
          code: v.literal("EMBEDDED_INADMISSIBLE"),
          /** Why the append was refused: the whole durable disposition. */
          refusal: admissionCodeValidator,
        }),
      ),
    }),
    v.object({
      ...fields,
      outcome: v.literal("rebase"),
      error: v.object({ code: v.literal("EMBEDDED_REBASE") }),
    }),
  );
}

const settlementInputFields = {
  mutationId: v.string(),
  inserts: v.array(v.object({ ordinal: v.number(), table: v.string(), id: v.string() })),
  schedules: v.array(v.object({ ordinal: v.number(), id: v.string() })),
  uploads: v.array(v.object({ ordinal: v.number(), url: v.string() })),
  revisions: v.array(v.object({ table: v.string(), rowId: v.string(), revId: v.string() })),
};

const [appliedSettlementInputValidator, ...failureSettlementInputMembers] =
  settlement(settlementInputFields).members;
export const failureSettlementInputValidator = v.union(...failureSettlementInputMembers);

export const settlementValidator = settlement({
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
  authoritative: v.array(changeValidator),
});

const commitFields = {
  replicaId: v.string(),
  commitSeq: v.int64(),
  consumedSeq: v.int64(),
  replayId: v.string(),
  fingerprint: v.string(),
  logicalFingerprint: v.string(),
  runtime: runtimeValidator,
  identity: v.string().optional(),
  /** The request this push arrived on; a later push on the same request must carry the same mutation. */
  tokenHash: v.string(),
  changes: v.array(changeValidator),
};

export const commitRequestValidator = v.union(
  v.object({
    ...commitFields,
    kind: v.literal("apply"),
    verification: v.union(
      v.object({
        kind: v.literal("ready"),
        witnesses: v.array(
          v.object({
            table: v.string(),
            rowId: v.string(),
            field: v.string(),
            epoch: v.number(),
            cursor: v.string().optional(),
            genesis: v.boolean(),
          }),
        ),
      }),
      v.object({
        kind: v.literal("conflict"),
        targets: v.array(v.object({ table: v.string(), rowId: v.string() })),
        reason: v.string().optional(),
      }),
      v.object({ kind: v.literal("unsupported") }),
    ),
    settlement: appliedSettlementInputValidator,
    merge: v.array(mergeEffectValidator),
    /** The id the replica minted for each row the replay inserted, by insert ordinal. */
    lineages: v.optional(v.array(v.object({ ordinal: v.number(), lineage: v.string() }))),
  }),
  v.object({
    ...commitFields,
    kind: v.literal("failure"),
    settlement: failureSettlementInputValidator,
    /** When the device ran the refused write: the time its kept revisions carry on both sides. */
    mutationTime: v.number().optional(),
    /** The device's after-image of each row the refused replay wrote, collaborative values included. */
    revisions: v.array(
      v.union(
        v.object({
          content: v.literal("value"),
          table: v.string(),
          rowId: v.string(),
          value: v.any(),
        }),
        v.object({ content: v.literal("deleted"), table: v.string(), rowId: v.string() }),
      ),
    ),
  }),
);

/**
 * `convex/server`'s `paginationOptsValidator`, restated so a replica running the component in the
 * browser never loads `convex/server`; it exports the same validator JSON, so the API is unchanged.
 */
export const paginationOptsValidator = v.object({
  numItems: v.number(),
  cursor: v.union(v.string(), v.null()),
  endCursor: v.optional(v.union(v.string(), v.null())),
  id: v.optional(v.number()),
  maximumRowsRead: v.optional(v.number()),
  maximumBytesRead: v.optional(v.number()),
});
