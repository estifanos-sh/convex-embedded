/* eslint-disable */
/**
 * Generated `ComponentApi` utility.
 *
 * THIS CODE IS AUTOMATICALLY GENERATED.
 *
 * To regenerate, run `npx convex dev`.
 * @module
 */

import type { FunctionReference } from "convex/server";

/**
 * A utility for referencing a Convex component's exposed API.
 *
 * Useful when expecting a parameter like `components.myComponent`.
 * Usage:
 * ```ts
 * async function myFunction(ctx: QueryCtx, component: ComponentApi) {
 *   return ctx.runQuery(component.someFile.someQuery, { ...args });
 * }
 * ```
 */
export type ComponentApi<Name extends string | undefined = string | undefined> = {
  crdt: {
    compact: FunctionReference<
      "action",
      "internal",
      { field: string; rowId: string; table: string },
      null,
      Name
    >;
    get: FunctionReference<
      "query",
      "internal",
      { field: string; rowId: string; table: string },
      {
        compaction?:
          | { state: "pending" }
          | { bytes: number; state: "complete" }
          | { failure: string; state: "failed" };
        detached: boolean;
        epoch: number;
        field: string;
        kind: "text" | "count" | "loro" | "set";
        rowId: string;
        table: string;
      } | null,
      Name
    >;
    list: FunctionReference<
      "query",
      "internal",
      {
        paginationOpts: {
          cursor: string | null;
          endCursor?: string | null;
          id?: number;
          maximumBytesRead?: number;
          maximumRowsRead?: number;
          numItems: number;
        };
        where?: { rowId: string; table: string } | { table: string } | { detached: boolean };
      },
      {
        continueCursor: string;
        isDone: boolean;
        page: Array<{
          compaction?:
            | { state: "pending" }
            | { bytes: number; state: "complete" }
            | { failure: string; state: "failed" };
          detached: boolean;
          epoch: number;
          field: string;
          kind: "text" | "count" | "loro" | "set";
          rowId: string;
          table: string;
        }>;
      },
      Name
    >;
    remove: FunctionReference<
      "mutation",
      "internal",
      {
        expectedEpoch: number;
        field: string;
        numItems: number;
        rowId: string;
        table: string;
      },
      { deleted: number; isDone: boolean },
      Name
    >;
  };
  file: {
    read: FunctionReference<
      "query",
      "internal",
      {
        paginationOpts: {
          cursor: string | null;
          endCursor?: string | null;
          id?: number;
          maximumBytesRead?: number;
          maximumRowsRead?: number;
          numItems: number;
        };
        state?: "referenced" | "unreferenced";
        updatedBefore?: number;
      },
      {
        continueCursor: string;
        isDone: boolean;
        page: Array<{
          references: number;
          storageId: string;
          updatedAt: number;
          version: number;
        }>;
      },
      Name
    >;
    remove: FunctionReference<
      "mutation",
      "internal",
      { expectedVersion: number; storageId: string },
      | { deletion: "deleted" }
      | { deletion: "missing" }
      | { deletion: "referenced" }
      | { deletion: "changed" },
      Name
    >;
  };
  mutation: {
    delete: FunctionReference<
      "mutation",
      "internal",
      {
        clientId?: string;
        identity?: { tokenIdentifier: string } | { identityKey: string };
        numItems: number;
        settledBefore: number;
      },
      { deleted: number; isDone: boolean },
      Name
    >;
    read: FunctionReference<
      "query",
      "internal",
      {
        acknowledged?: boolean;
        identity?: { tokenIdentifier: string } | { identityKey: string };
        paginationOpts: {
          cursor: string | null;
          endCursor?: string | null;
          id?: number;
          maximumBytesRead?: number;
          maximumRowsRead?: number;
          numItems: number;
        };
        settledBefore?: number;
      },
      {
        continueCursor: string;
        isDone: boolean;
        page: Array<{
          acknowledged: boolean;
          clientId: string;
          identity?: string;
          mutationId: string;
          outcome: "applied" | "conflict" | "rejected";
          settledAt: number;
        }>;
      },
      Name
    >;
  };
  protocol: {
    acknowledge: FunctionReference<
      "mutation",
      "internal",
      { identity?: string; replayId: string },
      null,
      Name
    >;
    causalRead: FunctionReference<
      "query",
      "internal",
      {
        cursor: string | null;
        epoch: number;
        field: string;
        rowId: string;
        table: string;
      },
      | { kind: "stale" }
      | {
          continueCursor: string | null;
          effects: Array<{
            bytes: ArrayBuffer;
            cursor: string;
            effectId: string;
            hash: string;
          }>;
          isDone: boolean;
        },
      Name
    >;
    checkpointRead: FunctionReference<
      "query",
      "internal",
      {
        checkpointId: string;
        cursor: string | null;
        epoch: number;
        field: string;
        rowId: string;
        table: string;
      },
      | { kind: "stale" }
      | {
          checkpoint: {
            bytes: number;
            epoch: number;
            hash: string;
            id: string;
            throughCursor?: string;
          };
          chunks: Array<{
            bytes: ArrayBuffer;
            hash: string;
            ordinal: number;
          }>;
          continueCursor: string | null;
          effects: Array<{
            bytes: ArrayBuffer;
            cursor: string;
            effectId: string;
            hash: string;
          }>;
          isDone: boolean;
        },
      Name
    >;
    commit: FunctionReference<
      "mutation",
      "internal",
      {
        request:
          | {
              acknowledgeReplayId?: string;
              changes: Array<
                | {
                    contentHash: string;
                    fields: any;
                    op: "put";
                    rowId: string;
                    table: string;
                  }
                | {
                    contentHash: string;
                    op: "del";
                    rowId: string;
                    table: string;
                  }
              >;
              clientId: string;
              crdt: Array<{
                effectId: string;
                field: string;
                hash: string;
                intent:
                  | {
                      delete: number;
                      index: number;
                      insert: string;
                      op: "splice";
                      seed?: string;
                    }
                  | { delta: number; op: "add"; seed?: string }
                  | { op: "add" | "delete"; seed?: string; value: any }
                  | { op: "apply"; updateHash: string }
                  | { op: "initialize"; value: any };
                kind: "text" | "count" | "loro" | "set";
                payload: ArrayBuffer;
                peerId: string;
                rowId: string;
                table: string;
              }>;
              files: Array<{ delta: number; storageId: string }>;
              fingerprint: string;
              identity?: string;
              kind: "apply";
              logicalFingerprint: string;
              replayId: string;
              runtime: {
                contractId: "sha256:73600ed7046c24a8a4bc08c0466e19572d92c5596645d44fa43bce84b8fb039c";
                moduleGraphHash: string;
                schemaHash: string;
              };
              settlement: {
                inserts: Array<{
                  id: string;
                  ordinal: number;
                  table: string;
                }>;
                mutationId: string;
                outcome: "applied";
                result: any;
                revisions: Array<{
                  revId: string;
                  rowId: string;
                  table: string;
                }>;
                schedules: Array<{ id: string; ordinal: number }>;
                uploads: Array<{ ordinal: number; url: string }>;
              };
              verification:
                | {
                    kind: "ready";
                    witnesses: Array<{
                      cursor?: string;
                      epoch: number;
                      field: string;
                      genesis: boolean;
                      rowId: string;
                      table: string;
                    }>;
                  }
                | {
                    kind: "conflict";
                    targets: Array<{ rowId: string; table: string }>;
                  }
                | { kind: "unsupported" };
            }
          | {
              acknowledgeReplayId?: string;
              changes: Array<
                | {
                    contentHash: string;
                    fields: any;
                    op: "put";
                    rowId: string;
                    table: string;
                  }
                | {
                    contentHash: string;
                    op: "del";
                    rowId: string;
                    table: string;
                  }
              >;
              clientId: string;
              fingerprint: string;
              identity?: string;
              kind: "failure";
              logicalFingerprint: string;
              replayId: string;
              revisions: Array<
                | {
                    content: "value";
                    rowId: string;
                    table: string;
                    value: any;
                  }
                | { content: "deleted"; rowId: string; table: string }
              >;
              runtime: {
                contractId: "sha256:73600ed7046c24a8a4bc08c0466e19572d92c5596645d44fa43bce84b8fb039c";
                moduleGraphHash: string;
                schemaHash: string;
              };
              settlement:
                | {
                    error: any;
                    inserts: Array<{
                      id: string;
                      ordinal: number;
                      table: string;
                    }>;
                    mutationId: string;
                    outcome: "conflict";
                    revisions: Array<{
                      revId: string;
                      rowId: string;
                      table: string;
                    }>;
                    schedules: Array<{ id: string; ordinal: number }>;
                    uploads: Array<{ ordinal: number; url: string }>;
                  }
                | {
                    error: any;
                    inserts: Array<{
                      id: string;
                      ordinal: number;
                      table: string;
                    }>;
                    mutationId: string;
                    outcome: "rejected";
                    revisions: Array<{
                      revId: string;
                      rowId: string;
                      table: string;
                    }>;
                    schedules: Array<{ id: string; ordinal: number }>;
                    uploads: Array<{ ordinal: number; url: string }>;
                  }
                | {
                    error: any;
                    inserts: Array<{
                      id: string;
                      ordinal: number;
                      table: string;
                    }>;
                    mutationId: string;
                    outcome: "rebase";
                    revisions: Array<{
                      revId: string;
                      rowId: string;
                      table: string;
                    }>;
                    schedules: Array<{ id: string; ordinal: number }>;
                    uploads: Array<{ ordinal: number; url: string }>;
                  };
            };
      },
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "applied";
          result: any;
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        }
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          error: any;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "conflict";
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        }
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          error: any;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "rejected";
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        }
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          error: any;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "rebase";
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        },
      Name
    >;
    installation: FunctionReference<"query", "internal", {}, string, Name>;
    materialize: FunctionReference<
      "query",
      "internal",
      {
        rows: Array<{ fields: Array<string>; rowId: string; table: string }>;
      },
      Array<{ rowId: string; table: string; values: any }>,
      Name
    >;
    pull: FunctionReference<
      "query",
      "internal",
      {
        rows: Array<{
          crdtFields: Array<string>;
          fields: any;
          rowId: string;
          table: string;
        }>;
        runtime: {
          contractId: "sha256:73600ed7046c24a8a4bc08c0466e19572d92c5596645d44fa43bce84b8fb039c";
          moduleGraphHash: string;
          schemaHash: string;
        };
      },
      {
        changes: Array<
          | {
              fields: any;
              op: "put";
              plainHash: string;
              rowId: string;
              table: string;
            }
          | { op: "del"; plainHash: string; rowId: string; table: string }
        >;
        crdt: Array<{
          checkpoint?: {
            bytes: number;
            hash: string;
            id: string;
            throughCursor?: string;
          };
          epoch: number;
          field: string;
          kind: "text" | "count" | "loro" | "set";
          latestCursor?: string;
          rowId: string;
          table: string;
        }>;
        members: Array<{ rowId: string; table: string }>;
      },
      Name
    >;
    replayConsume: FunctionReference<
      "mutation",
      "internal",
      { functionName: string; requestId: string },
      {
        acknowledgeReplayId?: string;
        clientId: string;
        crdt: Array<{
          effectId: string;
          field: string;
          hash: string;
          intent:
            | {
                delete: number;
                index: number;
                insert: string;
                op: "splice";
                seed?: string;
              }
            | { delta: number; op: "add"; seed?: string }
            | { op: "add" | "delete"; seed?: string; value: any }
            | { op: "apply"; updateHash: string }
            | { op: "initialize"; value: any };
          kind: "text" | "count" | "loro" | "set";
          payload: ArrayBuffer;
          peerId: string;
          rowId: string;
          table: string;
        }>;
        fingerprint: string;
        inserts: Array<{
          mutationId: string;
          ordinal: number;
          table: string;
        }>;
        kind: "push";
        logicalFingerprint: string;
        mutationId: string;
        mutationTime: number;
        randomSeed: string;
        reads: Array<
          | {
              crdt: Array<{ cursor?: string; epoch: number; field: string }>;
              kind: "point";
              plainHash: string;
              rowId: string;
              table: string;
            }
          | {
              equality: Array<{ commitTs?: true; field: string; value: any }>;
              index?: string;
              kind: "range";
              limit?: number;
              lower?: {
                commitTs?: true;
                field: string;
                inclusive: boolean;
                value: any;
              };
              membersHash: string;
              order: "asc" | "desc";
              table: string;
              upper?: {
                commitTs?: true;
                field: string;
                inclusive: boolean;
                value: any;
              };
            }
        >;
        replayId: string;
        resultHash: string;
        revisionCheckpoints: Array<{
          operation: "create" | "retain";
          ordinal: number;
          rowId: string;
          snapshots: Array<{
            bytes: ArrayBuffer;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
          }>;
          table: string;
        }>;
        runtime: {
          contractId: "sha256:73600ed7046c24a8a4bc08c0466e19572d92c5596645d44fa43bce84b8fb039c";
          moduleGraphHash: string;
          schemaHash: string;
        };
        schedules: Array<{ mutationId: string; ordinal: number }>;
        uploads: Array<{ mutationId: string; ordinal: number }>;
      } | null,
      Name
    >;
    replayWrite: FunctionReference<
      "mutation",
      "internal",
      {
        acknowledgeReplayId?: string;
        clientId: string;
        crdt: Array<{
          effectId: string;
          field: string;
          hash: string;
          intent:
            | {
                delete: number;
                index: number;
                insert: string;
                op: "splice";
                seed?: string;
              }
            | { delta: number; op: "add"; seed?: string }
            | { op: "add" | "delete"; seed?: string; value: any }
            | { op: "apply"; updateHash: string }
            | { op: "initialize"; value: any };
          kind: "text" | "count" | "loro" | "set";
          payload: ArrayBuffer;
          peerId: string;
          rowId: string;
          table: string;
        }>;
        expiresAt: number;
        fingerprint: string;
        functionName: string;
        identity?: string;
        inserts: Array<{
          mutationId: string;
          ordinal: number;
          table: string;
        }>;
        kind: "push";
        logicalFingerprint: string;
        mutationId: string;
        mutationTime: number;
        randomSeed: string;
        reads: Array<
          | {
              crdt: Array<{ cursor?: string; epoch: number; field: string }>;
              kind: "point";
              plainHash: string;
              rowId: string;
              table: string;
            }
          | {
              equality: Array<{ commitTs?: true; field: string; value: any }>;
              index?: string;
              kind: "range";
              limit?: number;
              lower?: {
                commitTs?: true;
                field: string;
                inclusive: boolean;
                value: any;
              };
              membersHash: string;
              order: "asc" | "desc";
              table: string;
              upper?: {
                commitTs?: true;
                field: string;
                inclusive: boolean;
                value: any;
              };
            }
        >;
        replayId: string;
        requestId: string;
        resultHash: string;
        revisionCheckpoints: Array<{
          operation: "create" | "retain";
          ordinal: number;
          rowId: string;
          snapshots: Array<{
            bytes: ArrayBuffer;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
          }>;
          table: string;
        }>;
        runtime: {
          contractId: "sha256:73600ed7046c24a8a4bc08c0466e19572d92c5596645d44fa43bce84b8fb039c";
          moduleGraphHash: string;
          schemaHash: string;
        };
        schedules: Array<{ mutationId: string; ordinal: number }>;
        tokenHash: string;
        uploads: Array<{ mutationId: string; ordinal: number }>;
      },
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "applied";
          result: any;
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        }
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          error: any;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "conflict";
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        }
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          error: any;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "rejected";
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        }
      | {
          authoritative: Array<
            | {
                fields: any;
                op: "put";
                plainHash: string;
                rowId: string;
                table: string;
              }
            | { op: "del"; plainHash: string; rowId: string; table: string }
          >;
          crdt: Array<{
            cursor: string;
            effectId: string;
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
            rowId: string;
            table: string;
          }>;
          error: any;
          inserts: Array<{ id: string; ordinal: number; table: string }>;
          mutationId: string;
          outcome: "rebase";
          revisions: Array<{ revId: string; rowId: string; table: string }>;
          schedules: Array<{ id: string; ordinal: number }>;
          uploads: Array<{ ordinal: number; url: string }>;
        }
      | null,
      Name
    >;
    settlementRead: FunctionReference<
      "query",
      "internal",
      { clientId: string; mutationId: string },
      {
        fingerprint: string;
        settlement:
          | {
              authoritative: Array<
                | {
                    fields: any;
                    op: "put";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
                | {
                    op: "del";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
              >;
              crdt: Array<{
                cursor: string;
                effectId: string;
                field: string;
                hash: string;
                kind: "text" | "count" | "loro" | "set";
                rowId: string;
                table: string;
              }>;
              inserts: Array<{ id: string; ordinal: number; table: string }>;
              mutationId: string;
              outcome: "applied";
              result: any;
              revisions: Array<{
                revId: string;
                rowId: string;
                table: string;
              }>;
              schedules: Array<{ id: string; ordinal: number }>;
              uploads: Array<{ ordinal: number; url: string }>;
            }
          | {
              authoritative: Array<
                | {
                    fields: any;
                    op: "put";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
                | {
                    op: "del";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
              >;
              crdt: Array<{
                cursor: string;
                effectId: string;
                field: string;
                hash: string;
                kind: "text" | "count" | "loro" | "set";
                rowId: string;
                table: string;
              }>;
              error: any;
              inserts: Array<{ id: string; ordinal: number; table: string }>;
              mutationId: string;
              outcome: "conflict";
              revisions: Array<{
                revId: string;
                rowId: string;
                table: string;
              }>;
              schedules: Array<{ id: string; ordinal: number }>;
              uploads: Array<{ ordinal: number; url: string }>;
            }
          | {
              authoritative: Array<
                | {
                    fields: any;
                    op: "put";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
                | {
                    op: "del";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
              >;
              crdt: Array<{
                cursor: string;
                effectId: string;
                field: string;
                hash: string;
                kind: "text" | "count" | "loro" | "set";
                rowId: string;
                table: string;
              }>;
              error: any;
              inserts: Array<{ id: string; ordinal: number; table: string }>;
              mutationId: string;
              outcome: "rejected";
              revisions: Array<{
                revId: string;
                rowId: string;
                table: string;
              }>;
              schedules: Array<{ id: string; ordinal: number }>;
              uploads: Array<{ ordinal: number; url: string }>;
            }
          | {
              authoritative: Array<
                | {
                    fields: any;
                    op: "put";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
                | {
                    op: "del";
                    plainHash: string;
                    rowId: string;
                    table: string;
                  }
              >;
              crdt: Array<{
                cursor: string;
                effectId: string;
                field: string;
                hash: string;
                kind: "text" | "count" | "loro" | "set";
                rowId: string;
                table: string;
              }>;
              error: any;
              inserts: Array<{ id: string; ordinal: number; table: string }>;
              mutationId: string;
              outcome: "rebase";
              revisions: Array<{
                revId: string;
                rowId: string;
                table: string;
              }>;
              schedules: Array<{ id: string; ordinal: number }>;
              uploads: Array<{ ordinal: number; url: string }>;
            };
      } | null,
      Name
    >;
    witnessRead: FunctionReference<
      "query",
      "internal",
      { rows: Array<{ rowId: string; table: string }> },
      Array<{
        crdt: Array<{ cursor?: string; epoch: number; field: string }>;
        rowId: string;
        table: string;
      }>,
      Name
    >;
  };
  remote: {
    client: {
      read: FunctionReference<
        "query",
        "internal",
        {
          contractId?: string;
          identity?: { tokenIdentifier: string } | { identityKey: string };
          lastSeenBefore?: number;
          moduleGraphHash?: string;
          paginationOpts: {
            cursor: string | null;
            endCursor?: string | null;
            id?: number;
            maximumBytesRead?: number;
            maximumRowsRead?: number;
            numItems: number;
          };
          retired?: boolean;
          schemaHash?: string;
        },
        {
          continueCursor: string;
          isDone: boolean;
          page: Array<{
            clientId: string;
            contractId: "sha256:73600ed7046c24a8a4bc08c0466e19572d92c5596645d44fa43bce84b8fb039c";
            identity?: string;
            lastPushAt?: number;
            lastSeenAt: number;
            moduleGraphHash: string;
            retired: boolean;
            schemaHash: string;
          }>;
        },
        Name
      >;
      retire: FunctionReference<
        "mutation",
        "internal",
        {
          clientId: string;
          expectedIdentity?: string;
          expectedLastSeenAt: number;
        },
        { retirement: "retired" } | { retirement: "missing" },
        Name
      >;
    };
  };
  rev: {
    checkpointWrite: FunctionReference<
      "mutation",
      "internal",
      {
        captureId: string;
        rowId: string;
        snapshots: Array<{
          bytes: ArrayBuffer;
          field: string;
          hash: string;
          kind: "text" | "count" | "loro" | "set";
        }>;
        table: string;
      },
      null,
      Name
    >;
    create: FunctionReference<
      "mutation",
      "internal",
      { deleted: boolean; rowId: string; table: string; value?: any },
      {
        crdt: Array<{
          field: string;
          hash: string;
          kind: "text" | "count" | "loro" | "set";
        }>;
        createdAt: number;
        deleted: boolean;
        groupId: string;
        origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
        parentRevId?: string;
        revId: string;
        rowId: string;
        status: "active" | "retained";
        table: string;
        value?: any;
      },
      Name
    >;
    createReplay: FunctionReference<
      "mutation",
      "internal",
      {
        captureId?: string;
        deleted: boolean;
        replay: { createdAt: number; mutationId: string; ordinal: number };
        rowId: string;
        snapshots?: Array<{
          bytes: ArrayBuffer;
          field: string;
          hash: string;
          kind: "text" | "count" | "loro" | "set";
        }>;
        table: string;
        value?: any;
      },
      {
        crdt: Array<{
          field: string;
          hash: string;
          kind: "text" | "count" | "loro" | "set";
        }>;
        createdAt: number;
        deleted: boolean;
        groupId: string;
        origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
        parentRevId?: string;
        revId: string;
        rowId: string;
        status: "active" | "retained";
        table: string;
        value?: any;
      },
      Name
    >;
    get: FunctionReference<
      "query",
      "internal",
      { revId: string; rowId: string; table: string },
      {
        crdt: Array<{
          field: string;
          hash: string;
          kind: "text" | "count" | "loro" | "set";
        }>;
        createdAt: number;
        deleted: boolean;
        groupId: string;
        origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
        parentRevId?: string;
        revId: string;
        rowId: string;
        status: "active" | "retained";
        table: string;
        value?: any;
      } | null,
      Name
    >;
    list: FunctionReference<
      "query",
      "internal",
      {
        paginationOpts: {
          cursor: string | null;
          endCursor?: string | null;
          id?: number;
          maximumBytesRead?: number;
          maximumRowsRead?: number;
          numItems: number;
        };
        where?: {
          createdBefore?: number;
          origin?: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
          rowId?: string;
          status?: "active" | "retained";
          table?: string;
        };
      },
      {
        continueCursor: string;
        isDone: boolean;
        page: Array<{
          crdt: Array<{
            field: string;
            hash: string;
            kind: "text" | "count" | "loro" | "set";
          }>;
          createdAt: number;
          deleted: boolean;
          groupId: string;
          origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          rowId: string;
          status: "active" | "retained";
          table: string;
          value?: any;
        }>;
      },
      Name
    >;
    remove: FunctionReference<
      "mutation",
      "internal",
      { numItems: number; revId: string; rowId: string; table: string },
      { deleted: number; isDone: boolean },
      Name
    >;
    restore: FunctionReference<
      "mutation",
      "internal",
      { revId: string; rowId: string; table: string },
      {
        crdt: Array<{
          field: string;
          hash: string;
          kind: "text" | "count" | "loro" | "set";
        }>;
        createdAt: number;
        deleted: boolean;
        groupId: string;
        origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
        parentRevId?: string;
        revId: string;
        rowId: string;
        status: "active" | "retained";
        table: string;
        value?: any;
      },
      Name
    >;
    retain: FunctionReference<
      "mutation",
      "internal",
      {
        captureId?: string;
        deleted: boolean;
        origin: "conflict" | "rejected" | "displaced" | "delete";
        rowId: string;
        table: string;
        value?: any;
      },
      {
        crdt: Array<{
          field: string;
          hash: string;
          kind: "text" | "count" | "loro" | "set";
        }>;
        createdAt: number;
        deleted: boolean;
        groupId: string;
        origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
        parentRevId?: string;
        revId: string;
        rowId: string;
        status: "active" | "retained";
        table: string;
        value?: any;
      },
      Name
    >;
  };
};
