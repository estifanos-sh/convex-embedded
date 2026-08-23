import type { ModuleMap } from "../runtime/runner";
import { actionGeneric, internalActionGeneric } from "convex/server";
import { v } from "convex/values";

import { get as crdtGet, list as crdtList, remove as crdtRemove } from "./crdt";
import { read as fileRead, remove as fileRemove } from "./file";
import { delete as mutationDelete, read as mutationCacheRead } from "./mutation";
import {
  acknowledge,
  commit,
  pull,
  replayConsume,
  replayWrite,
  settlementRead,
  witnessRead,
} from "./protocol";
import { read as clientRead, retire as clientRetire } from "./remote/client";
import {
  checkpointWrite as revisionCheckpointWrite,
  create,
  createLocal,
  createReplay,
  get,
  list,
  remove as revisionRemove,
  restoreRead,
  retain,
  retainLocal,
  restore,
} from "./rev";

const crdtCompactLocal = actionGeneric({
  args: { table: v.string(), rowId: v.string(), field: v.string() },
  returns: v.null(),
  handler: () => null,
});

/** Package-owned component modules recognized by the local runtime. @internal */
export const embeddedComponentModules: ModuleMap = {
  crdt: { compact: crdtCompactLocal, get: crdtGet, list: crdtList, remove: crdtRemove },
  "crdt/compaction": {
    // Hosted compaction owns the authoritative checkpoint; local execution must not create pending work.
    run: internalActionGeneric({
      args: { checkpointId: v.string() },
      returns: v.null(),
      handler: () => null,
    }),
  },
  file: { read: fileRead, remove: fileRemove },
  mutation: { delete: mutationDelete, read: mutationCacheRead },
  protocol: {
    acknowledge,
    commit,
    pull,
    replayConsume,
    replayWrite,
    settlementRead,
    witnessRead,
  },
  "remote/client": { read: clientRead, retire: clientRetire },
  rev: {
    checkpointWrite: revisionCheckpointWrite,
    create,
    createLocal,
    createReplay,
    remove: revisionRemove,
    get,
    list,
    restoreRead,
    retain,
    retainLocal,
    restore,
  },
};
