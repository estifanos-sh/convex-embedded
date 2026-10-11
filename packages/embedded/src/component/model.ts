import { v, type Infer, type PropertyValidators } from "convex/values";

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

export const effectWireValidator = v.object({
  effectId: v.bytes(),
  cursor: v.int64(),
  bytes: v.bytes(),
  hash: v.bytes(),
  /**
   * For a field with a state image, what resolving this effect's witnesses reads below the
   * image's cut (`merge::image::Learned`): a replica standing on the image learns it first.
   */
  learned: v.optional(v.bytes()),
});

/**
 * Where a state image's transfer stands: at a chunk of the image, or past a commit of the log
 * beyond the image's cut; `null` starts at its first chunk.
 */
export const imageCursorValidator = v.union(
  v.object({ chunk: v.number() }),
  v.object({ commit: v.int64() }),
  v.null(),
);

export type ImageCursor = Infer<typeof imageCursorValidator>;

export const mergeCheckpointManifestValidator = v.object({
  id: v.string(),
  bytes: v.number(),
  hash: v.bytes(),
  throughCursor: v.int64().optional(),
});

/**
 * A field's manifest as a page carries it, read from its row alone. `lineage` is the field's
 * canonical lineage key: the key the deployment recorded first, which every replica scopes the
 * field's identities by. `latestCursor` is the commit of its newest group: a replica that has
 * accepted the field through it holds every group, and any other pulls the history it lacks. A
 * `lazy` entry is a field the query did not disclose: kind and lineage alone, so a replica can
 * hold the field.
 */
export const pullMergeValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  lineage: v.bytes(),
  lazy: v.literal(true).optional(),
  latestCursor: v.int64().optional(),
});

/**
 * An effect a replay carries. It names no actor: every group its payload holds names its own,
 * and a payload's groups share one.
 */
export const mergeEffectValidator = v.object({
  effectId: v.bytes(),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  kind: mergeKindValidator,
  payload: v.bytes(),
  hash: v.bytes(),
  intent: v.union(
    v.object({ op: v.literal("merge") }),
    // A document's seed carries the shape its writer authored it under, so the component
    // compiles the same group from the same plan.
    v.object({ op: v.literal("initialize"), value: v.any(), shape: v.optional(v.any()) }),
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
});

/**
 * The edits a mutation no device ran made to one field: the plan the diff of its patched value
 * compiled into, and the group `writer` named for it. It names no actor, counter, or context; the
 * component authors it as the field's hosted writer.
 */
export const editRequestValidator = v.object({
  ...writerRequestValidator.fields,
  plan: v.bytes(),
  group: v.bytes(),
});

/**
 * A mutation's edits to one field so far, which its later reads see: a hosted plan the writer
 * authors next, or the first `operations` of the group a device carried.
 */
export const previewRequestValidator = v.object({
  ...writerRequestValidator.fields,
  source: v.union(
    v.object({ plan: v.bytes(), group: v.bytes() }),
    v.object({ update: v.bytes(), operations: v.number() }),
  ),
});

/** The group a hosted edit authored, for the schema only the application holds. */
export const editedValidator = v.object({ update: v.bytes() });

/**
 * A hosted mutation's write of a document or a rich text: the value it wrote, in lineage ids, the
 * shape the field renders in, and for a document the nested kinds its projection declares.
 */
export const writeRequestValidator = v.object({
  ...writerRequestValidator.fields,
  value: v.any(),
  shape: v.optional(v.any()),
  document: v.optional(v.any()),
});

/** The group a write authored and the field's value with it; neither when it changed nothing. */
export const writtenValidator = v.object({
  update: v.optional(v.bytes()),
  value: v.optional(v.any()),
});

/** A text container of a field (`null` for its root) and the index a read locates in it. */
export const locateRequestValidator = v.object({
  ...writerRequestValidator.fields,
  container: v.union(v.null(), v.object({ bytes: v.bytes(), key: v.string() })),
  index: v.number(),
});

/** A carried group's base: the field at its context. */
export const cutRequestValidator = v.object({
  ...writerRequestValidator.fields,
  update: v.optional(v.bytes()),
  shape: v.optional(v.any()),
});

/** A replicated row a read asks the component for: the fields it syncs and those it renders. */
export const mirrorRequestValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.array(v.string()),
  render: v.array(v.string()),
  shapes: v.optional(v.any()),
});

/**
 * A replicated row as the component holds it: the lineage id of a row a replica inserted
 * offline, each named field's lineage key and the commit of its newest group, and the rendered
 * value of each field asked.
 */
export const copyRequestValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  /** Every collaborative field the row's table declares. */
  fields: v.array(v.string()),
  /** Those whose group this commit landed, or the insert seeded, whose copy is rewritten. */
  render: v.array(v.string()),
  /** The rendered value of each of them a write already read back. */
  values: v.optional(v.any()),
  shapes: v.optional(v.any()),
  /** The id the replica that inserted the row offline minted for it. */
  lineage: v.optional(v.string()),
});

export const mirroredValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  lineage: v.optional(v.string()),
  fields: v.array(
    v.object({ field: v.string(), lineage: v.bytes(), cursor: v.optional(v.int64()) }),
  ),
  values: v.any(),
});

/**
 * What a replay asks before its handler runs: whether the ledger already holds it, whether the
 * replay it was sent behind landed, and the cut of each group it carries.
 */
export const prepareRequestValidator = v.object({
  identity: v.string().optional(),
  mutationId: v.string(),
  replayId: v.string(),
  /** The mutation this replay was sent behind while that one was unanswered. */
  after: v.optional(v.string()),
  cuts: v.array(cutRequestValidator),
  /** The rows the replay names, as its handler's reads will ask the component for them. */
  rows: v.array(mirrorRequestValidator),
});

/** The scalar a carried group's cut renders at each index asked. */
export const scalarsRequestValidator = v.object({
  ...writerRequestValidator.fields,
  update: v.bytes(),
  indexes: v.array(v.number()),
});

export const cutValidator = v.object({
  value: v.any(),
  structure: v.optional(
    v.object({ table: v.any(), placements: v.any(), carried: v.any(), lineage: v.bytes() }),
  ),
  /** The group's context predates the checkpoint: `value` is the field as it stands. */
  stale: v.optional(v.boolean()),
});

/**
 * The ledger's answer for a replay, and each carried group's cut or the admission law that
 * refuses it.
 */
export const preparedValidator = v.object({
  /** The ledger holds this mutation already: its settlement is the settle path's to answer. */
  settled: v.boolean(),
  /** The replay it was sent behind has no record: it did not land, so this one must not. */
  behind: v.boolean(),
  cuts: v.array(v.union(v.object({ cut: cutValidator }), v.object({ refusal: v.string() }))),
  rows: v.array(mirroredValidator),
});

/** The scalar a text renders at an index, and its value. */
export const locatedValidator = v.object({ scalar: v.bytes(), value: v.string() });

/** The arena a checkpoint names: the digest of each tree and the groups it holds. */
export const arenaValidator = v.object({
  values: v.bytes(),
  causal: v.bytes(),
  count: v.number(),
});

export const retentionReasonValidator = v.union(v.literal("export"), v.literal("read"));

/** What one collection pass deleted, whether the field has more to collect, and what held it back. */
export const collectedValidator = v.object({
  deleted: v.number(),
  isDone: v.boolean(),
  /** The checkpoints this call deleted: the read tokens it invalidated, in cursor order. */
  invalidated: v.array(v.id("checkpoints")),
  held: v.array(
    v.object({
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

/** The three ways a mutation settles, each over the same fields; a rebase never reaches the ledger. */
function settlement<Fields extends PropertyValidators>(fields: Fields) {
  return v.union(
    v.object({ ...fields, outcome: v.literal("applied"), result: v.any() }),
    v.object({
      ...fields,
      outcome: v.literal("rejected"),
      error: v.union(
        v.object({
          code: v.literal("EMBEDDED_REJECTED"),
          /** Bounded diagnostic text, never part of the durable disposition. */
          reason: v.string().optional(),
          /**
           * The `ConvexError` data the handler threw, which a Convex client reads as
           * `error.data`; absent when it threw any other error, which Convex redacts.
           */
          data: v.optional(v.any()),
        }),
        v.object({
          code: v.literal("EMBEDDED_INADMISSIBLE"),
          /** Why the append was refused: the whole durable disposition. */
          refusal: admissionCodeValidator,
          /** Bounded diagnostic text, such as the Convex limit a replay would cross. */
          reason: v.string().optional(),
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
  /** The revision the run made for each create and retain checkpoint it was carried. */
  revisions: v.array(v.object({ ordinal: v.number(), revId: v.string() })),
};

const [appliedSettlementInputValidator, ...failureSettlementInputMembers] =
  settlement(settlementInputFields).members;
export const failureSettlementInputValidator = v.union(...failureSettlementInputMembers);

export const settlementValidator = settlement({
  ...settlementInputFields,
  merge: v.array(
    v.object({
      effectId: v.bytes(),
      table: v.string(),
      rowId: v.string(),
      field: v.string(),
      kind: mergeKindValidator,
      hash: v.bytes(),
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

/**
 * A row a replicated mutation wrote, as the fan finds what held it: its id, and each field its
 * table's indexes read, encoded as one `IndexKey` element. A deleted row has no keys.
 */
export const changedRowValidator = v.object({
  table: v.string(),
  id: v.string(),
  keys: v.array(v.object({ field: v.string(), key: v.bytes() })),
});

export const commitRequestValidator = v.union(
  v.object({
    ...commitFields,
    kind: v.literal("apply"),
    /**
     * The caller's identity key (`identityKeyOf`), which a component cannot read for itself: the
     * provisional lineage of each row the replay inserts derives from it, and it owns the
     * prefixes of the ids it mints.
     */
    identityKey: v.string(),
    /**
     * The root the pushing replica was first minted as, which its reclaims keep. With the identity
     * key it names the owner every device actor and id prefix is bound to.
     */
    replicaRoot: v.string(),
    /** The collaborative fields the run read without writing, which must not have moved. */
    witnesses: v.array(
      v.object({
        table: v.string(),
        rowId: v.string(),
        field: v.string(),
        cursor: v.int64().optional(),
        genesis: v.boolean(),
      }),
    ),
    settlement: appliedSettlementInputValidator,
    merge: v.array(mergeEffectValidator),
    /** The id the replica minted for each row the replay inserted, by insert ordinal. */
    lineages: v.optional(v.array(v.object({ ordinal: v.number(), lineage: v.string() }))),
    /** The rows the run wrote, handed to the fan in the commit's transaction. */
    changed: v.array(changedRowValidator),
    /** The rows whose copy the caller rewrites once the commit lands, read in the same call. */
    copies: v.array(copyRequestValidator),
  }),
  v.object({
    ...commitFields,
    kind: v.literal("failure"),
    settlement: failureSettlementInputValidator,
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
