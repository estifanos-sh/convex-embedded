/** A component commit as a replica sends it, over the in-memory component database. */

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { commitTsPlaceholder } from "../../src/runtime/value";
import { database } from "./database";

export type CommitEffect = {
  effectId: string;
  actorId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "set" | "doc";
  paged: boolean;
  payload: ArrayBuffer;
  hash: string;
  intent: unknown;
};

/** One commit of `merge`; `sequence` distinguishes the commits one replica makes in turn. */
export function commitRequest(merge: CommitEffect[], witnesses: unknown[] = [], sequence = 1) {
  return {
    kind: "apply",
    replicaId: "00000000000000000000000000000001",
    commitSeq: BigInt(sequence),
    consumedSeq: BigInt(sequence - 1),
    replayId: `replay:${sequence}`,
    fingerprint: `fingerprint:${sequence}`,
    logicalFingerprint: `logical:${sequence}`,
    tokenHash: `token:${sequence}`,
    runtime: {
      schemaHash: "schema:1",
      moduleGraphHash: "modules:1",
      contractId: CURRENT_WIRE_CONTRACT_ID,
    },
    verification: { kind: "ready", witnesses },
    settlement: {
      mutationId: `mutation:${sequence}`,
      inserts: [],
      schedules: [],
      uploads: [],
      revisions: [],
      outcome: "applied",
      result: null,
    },
    changes: [],
    merge,
    files: [],
  };
}

// `db.vars.commitTs` is the real unresolved placeholder a Convex mutation hands a handler, not a
// number: a fixture that substitutes a number hides every misuse that stringifies it.
export function transactionMeta(bytesWritten: number) {
  return {
    getTransactionMetrics: async () => ({ bytesWritten: { remaining: bytesWritten, used: 0 } }),
  };
}

export function commitContext(store = database({})) {
  return {
    db: { ...store.db, vars: { commitTs: commitTsPlaceholder }, replace: async () => undefined },
    meta: transactionMeta(8 * 1024 * 1024),
    scheduler: { runAfter: async () => undefined },
  };
}
