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
        kind: "text" | "count" | "doc" | "set";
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
          kind: "text" | "count" | "doc" | "set";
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
        identity: { tokenIdentifier: string } | { identityKey: string };
        numItems: number;
        replicaId: string;
      },
      { deleted: number; isDone: boolean },
      Name
    >;
    read: FunctionReference<
      "query",
      "internal",
      {
        identity: { tokenIdentifier: string } | { identityKey: string };
        paginationOpts: {
          cursor: string | null;
          endCursor?: string | null;
          id?: number;
          maximumBytesRead?: number;
          maximumRowsRead?: number;
          numItems: number;
        };
        replicaId: string;
      },
      {
        continueCursor: string;
        isDone: boolean;
        page: Array<{
          commitSeq: bigint;
          mutationId: string;
          outcome: "applied" | "conflict" | "rejected";
          reclaimable: boolean;
          replicaId: string;
        }>;
      },
      Name
    >;
  };
  protocol: {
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
              commitSeq: bigint;
              consumedSeq: bigint;
              crdt: Array<{
                actorId: string;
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
                kind: "text" | "count" | "doc" | "set";
                payload: ArrayBuffer;
                rowId: string;
                table: string;
              }>;
              files: Array<{ delta: number; storageId: string }>;
              fingerprint: string;
              identity?: string;
              kind: "apply";
              logicalFingerprint: string;
              replayId: string;
              replicaId: string;
              runtime: {
                contractId: "sha256:e8bc237204173e7a82f0ecc97b2d2f48aec6473d135c7e70694e4dfbd1647546";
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
              commitSeq: bigint;
              consumedSeq: bigint;
              fingerprint: string;
              identity?: string;
              kind: "failure";
              logicalFingerprint: string;
              replayId: string;
              replicaId: string;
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
                contractId: "sha256:e8bc237204173e7a82f0ecc97b2d2f48aec6473d135c7e70694e4dfbd1647546";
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
            kind: "text" | "count" | "doc" | "set";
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
            kind: "text" | "count" | "doc" | "set";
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
            kind: "text" | "count" | "doc" | "set";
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
            kind: "text" | "count" | "doc" | "set";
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
    materialize: FunctionReference<
      "query",
      "internal",
      {
        rows: Array<{ fields: Array<string>; rowId: string; table: string }>;
      },
      Array<{ rowId: string; table: string; values: any }>,
      Name
    >;
    progress: FunctionReference<
      "mutation",
      "internal",
      { consumedSeq: bigint; identity?: string; replicaId: string },
      null,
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
          contractId: "sha256:e8bc237204173e7a82f0ecc97b2d2f48aec6473d135c7e70694e4dfbd1647546";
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
            epoch: number;
            hash: string;
            id: string;
            throughCursor?: string;
          };
          epoch: number;
          field: string;
          kind: "text" | "count" | "doc" | "set";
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
        commitSeq: bigint;
        consumedSeq: bigint;
        crdt: Array<{
          actorId: string;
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
          kind: "text" | "count" | "doc" | "set";
          payload: ArrayBuffer;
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
        replicaId: string;
        resultHash: string;
        revisionCheckpoints: Array<{
          operation: "create" | "retain";
          ordinal: number;
          rowId: string;
          snapshots: Array<{
            bytes: ArrayBuffer;
            field: string;
            hash: string;
            kind: "text" | "count" | "doc" | "set";
          }>;
          table: string;
        }>;
        runtime: {
          contractId: string;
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
        commitSeq: bigint;
        consumedSeq: bigint;
        crdt: Array<{
          actorId: string;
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
          kind: "text" | "count" | "doc" | "set";
          payload: ArrayBuffer;
          rowId: string;
          table: string;
        }>;
        expiresAt: number;
        fingerprint: string;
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
        replicaId: string;
        resultHash: string;
        revisionCheckpoints: Array<{
          operation: "create" | "retain";
          ordinal: number;
          rowId: string;
          snapshots: Array<{
            bytes: ArrayBuffer;
            field: string;
            hash: string;
            kind: "text" | "count" | "doc" | "set";
          }>;
          table: string;
        }>;
        runtime: {
          contractId: "sha256:e8bc237204173e7a82f0ecc97b2d2f48aec6473d135c7e70694e4dfbd1647546";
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
            kind: "text" | "count" | "doc" | "set";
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
            kind: "text" | "count" | "doc" | "set";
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
            kind: "text" | "count" | "doc" | "set";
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
            kind: "text" | "count" | "doc" | "set";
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
  rev: {
    create: FunctionReference<
      "mutation",
      "internal",
      { deleted: boolean; rowId: string; table: string; value?: any },
      {
        crdt: Array<{
          field: string;
          hash: string;
          kind: "text" | "count" | "doc" | "set";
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
          kind: "text" | "count" | "doc" | "set";
        }>;
        table: string;
        value?: any;
      },
      {
        crdt: Array<{
          field: string;
          hash: string;
          kind: "text" | "count" | "doc" | "set";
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
          kind: "text" | "count" | "doc" | "set";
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
            kind: "text" | "count" | "doc" | "set";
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
          kind: "text" | "count" | "doc" | "set";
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
          kind: "text" | "count" | "doc" | "set";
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
