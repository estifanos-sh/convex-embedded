import { v } from "convex/values";

export const crdtKindValidator = v.union(
  v.literal("text"),
  v.literal("count"),
  v.literal("loro"),
  v.literal("set"),
);

/**
 * The kind an application reads, where `doc` is what `crdtKindValidator` stores as `loro`.
 *
 * @remarks
 * The stored token is durable data — it is a column of four component tables, a local SQLite
 * value, and a push-wire discriminator — so it cannot be renamed without migrating every
 * deployment and every device. The vendor is translated away at the read instead.
 */
export const publicCrdtKindValidator = v.union(
  v.literal("text"),
  v.literal("count"),
  v.literal("doc"),
  v.literal("set"),
);

/** Translates one stored kind into the vocabulary an application reads. */
export function publicCrdtKind(kind: "text" | "count" | "loro" | "set") {
  return kind === "loro" ? ("doc" as const) : kind;
}

export const deleteResultValidator = v.object({ deleted: v.number(), isDone: v.boolean() });

export function deleteResult(deleted: number, isDone: boolean) {
  return { deleted, isDone };
}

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

export const failureSettlementInputValidator = v.union(
  v.object({ ...settlementInputFields, outcome: v.literal("conflict"), error: v.any() }),
  v.object({ ...settlementInputFields, outcome: v.literal("rejected"), error: v.any() }),
  v.object({ ...settlementInputFields, outcome: v.literal("rebase"), error: v.any() }),
);

export const settlementFields = {
  ...settlementInputFields,
  crdt: v.array(
    v.object({
      effectId: v.string(),
      table: v.string(),
      rowId: v.string(),
      field: v.string(),
      kind: crdtKindValidator,
      hash: v.string(),
      cursor: v.string(),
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
  v.object({ ...settlementFields, outcome: v.literal("conflict"), error: v.any() }),
  v.object({ ...settlementFields, outcome: v.literal("rejected"), error: v.any() }),
  v.object({ ...settlementFields, outcome: v.literal("rebase"), error: v.any() }),
);

/** The authoritative image a settlement carries for one change: the row, keyed by its plain hash. */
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
  crdtFields: v.array(v.string()),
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

/**
 * Checkpoint identity on the wire is `(epoch, throughCursor)`: an in-push fold rewrites a field's
 * checkpoint within one epoch, so a reader that drops `epoch` cannot tell a fold from a reroot.
 * Every endpoint that names a checkpoint manifest shares this validator so the shapes cannot drift.
 */
export const crdtCheckpointManifestValidator = v.object({
  id: v.string(),
  epoch: v.number(),
  bytes: v.number(),
  hash: v.string(),
  throughCursor: v.optional(v.string()),
});

export const pullCrdtValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: crdtKindValidator,
  epoch: v.number(),
  checkpoint: v.optional(crdtCheckpointManifestValidator),
  latestCursor: v.optional(v.string()),
});

const crdtIntentValidator = v.union(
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
  v.object({ op: v.literal("apply"), updateHash: v.string() }),
  v.object({ op: v.literal("initialize"), value: v.any() }),
);

export const crdtEffectValidator = v.object({
  effectId: v.string(),
  peerId: v.string(),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: crdtKindValidator,
  payload: v.bytes(),
  hash: v.string(),
  intent: crdtIntentValidator,
});

export const crdtEffectReferenceValidator = v.object({
  effectId: v.string(),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: crdtKindValidator,
  hash: v.string(),
  peerId: v.string(),
  intent: crdtIntentValidator,
});

export const revisionCheckpointValidator = v.object({
  ordinal: v.number(),
  operation: v.union(v.literal("create"), v.literal("retain")),
  table: v.string(),
  rowId: v.string(),
  snapshots: v.array(
    v.object({
      field: v.string(),
      kind: crdtKindValidator,
      bytes: v.bytes(),
      hash: v.string(),
    }),
  ),
});

export const revisionCheckpointReferenceValidator = v.object({
  captureId: v.string(),
  ordinal: v.number(),
  operation: v.union(v.literal("create"), v.literal("retain")),
  table: v.string(),
  rowId: v.string(),
  snapshots: v.array(
    v.object({
      field: v.string(),
      kind: crdtKindValidator,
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

const readBoundValidator = v.object({
  field: v.string(),
  value: v.any(),
  inclusive: v.boolean(),
  commitTs: v.optional(v.literal(true)),
});

export const readWitnessValidator = v.union(
  v.object({
    kind: v.literal("point"),
    table: v.string(),
    rowId: v.string(),
    plainHash: v.string(),
    crdt: v.array(
      v.object({
        field: v.string(),
        epoch: v.number(),
        cursor: v.optional(v.string()),
      }),
    ),
  }),
  v.object({
    kind: v.literal("range"),
    table: v.string(),
    index: v.optional(v.string()),
    equality: v.array(
      v.object({ field: v.string(), value: v.any(), commitTs: v.optional(v.literal(true)) }),
    ),
    limit: v.optional(v.number()),
    lower: v.optional(readBoundValidator),
    upper: v.optional(readBoundValidator),
    order: v.union(v.literal("asc"), v.literal("desc")),
    membersHash: v.string(),
  }),
);
