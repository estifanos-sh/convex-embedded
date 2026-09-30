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
export type ComponentApi<Name extends string | undefined = string | undefined> =
  {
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
      collect: FunctionReference<
        "mutation",
        "internal",
        { fieldId: string; limit: number },
        {
          deleted: number;
          held: Array<{
            checkpointId?: string;
            epoch: number;
            reason: "restore" | "export" | "read";
          }>;
          invalidated: Array<string>;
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
                commitSeq: bigint;
                consumedSeq: bigint;
                fingerprint: string;
                identity?: string;
                kind: "apply";
                logicalFingerprint: string;
                merge: Array<{
                  actorId: string;
                  effectId: string;
                  field: string;
                  hash: string;
                  intent:
                    | { op: "merge"; updateHash: string }
                    | { op: "initialize"; value: any };
                  kind: "text" | "count" | "doc" | "set";
                  paged: boolean;
                  payload: ArrayBuffer;
                  rowId: string;
                  table: string;
                }>;
                replayId: string;
                replicaId: string;
                runtime: {
                  contractId: "sha256:20a0be0f11e45d8c8dcec04dee723af98d42ccf5e4cf92cfa44aa8c87264a7c2";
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
                tokenHash: string;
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
                      reason?: string;
                      targets: Array<{ rowId: string; table: string }>;
                    }
                  | { kind: "unsupported" };
              }
            | {
                changes: Array<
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
                commitSeq: bigint;
                consumedSeq: bigint;
                fingerprint: string;
                identity?: string;
                kind: "failure";
                logicalFingerprint: string;
                mutationTime?: number;
                replayId: string;
                replicaId: string;
                revisions: Array<
                  | {
                      content: "value";
                      rowId: string;
                      snapshots: Array<{
                        bytes: ArrayBuffer;
                        field: string;
                        hash: string;
                        kind: "text" | "count" | "doc" | "set";
                      }>;
                      table: string;
                      value: any;
                    }
                  | {
                      content: "fields";
                      rowId: string;
                      snapshots: Array<{
                        bytes: ArrayBuffer;
                        field: string;
                        hash: string;
                        kind: "text" | "count" | "doc" | "set";
                      }>;
                      table: string;
                    }
                  | { content: "deleted"; rowId: string; table: string }
                >;
                runtime: {
                  contractId: "sha256:20a0be0f11e45d8c8dcec04dee723af98d42ccf5e4cf92cfa44aa8c87264a7c2";
                  moduleGraphHash: string;
                  schemaHash: string;
                };
                settlement:
                  | {
                      error: { code: "EMBEDDED_CONFLICT"; reason?: string };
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
                      error:
                        | {
                            code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE";
                            reason?: string;
                          }
                        | {
                            code: "EMBEDDED_INADMISSIBLE";
                            refusal:
                              | "actorChain"
                              | "actorMismatch"
                              | "containerKindMismatch"
                              | "contextMismatch"
                              | "crossActorVisibility"
                              | "crossContainerReference"
                              | "declaredLengthMismatch"
                              | "dependencyCycle"
                              | "duplicateIdentity"
                              | "emptyGroup"
                              | "foreignEpoch"
                              | "foreignField"
                              | "intentMismatch"
                              | "invalidTextMarkRange"
                              | "invalidUtf8"
                              | "limitExceeded"
                              | "memberSchemaMismatch"
                              | "mixedVisibilityGroup"
                              | "nonCanonical"
                              | "noncausalReference"
                              | "ownerNotUnique"
                              | "ownershipCycle"
                              | "referenceKindMismatch"
                              | "requirementNotHeld"
                              | "scalarOffsetOverflow"
                              | "scalarOutOfRange"
                              | "selfDependency"
                              | "structuralIdentityNotLive"
                              | "targetNotLive"
                              | "trailingBytes"
                              | "truncated"
                              | "unadmitted"
                              | "unknownDependency"
                              | "unknownReference"
                              | "unknownTag"
                              | "zeroActor";
                          };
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
                      error: { code: "EMBEDDED_REBASE" };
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
                tokenHash: string;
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
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            merge: Array<{
              effectId: string;
              field: string;
              hash: string;
              kind: "text" | "count" | "doc" | "set";
              rowId: string;
              table: string;
            }>;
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
            error: { code: "EMBEDDED_CONFLICT"; reason?: string };
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            merge: Array<{
              effectId: string;
              field: string;
              hash: string;
              kind: "text" | "count" | "doc" | "set";
              rowId: string;
              table: string;
            }>;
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
            error:
              | {
                  code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE";
                  reason?: string;
                }
              | {
                  code: "EMBEDDED_INADMISSIBLE";
                  refusal:
                    | "actorChain"
                    | "actorMismatch"
                    | "containerKindMismatch"
                    | "contextMismatch"
                    | "crossActorVisibility"
                    | "crossContainerReference"
                    | "declaredLengthMismatch"
                    | "dependencyCycle"
                    | "duplicateIdentity"
                    | "emptyGroup"
                    | "foreignEpoch"
                    | "foreignField"
                    | "intentMismatch"
                    | "invalidTextMarkRange"
                    | "invalidUtf8"
                    | "limitExceeded"
                    | "memberSchemaMismatch"
                    | "mixedVisibilityGroup"
                    | "nonCanonical"
                    | "noncausalReference"
                    | "ownerNotUnique"
                    | "ownershipCycle"
                    | "referenceKindMismatch"
                    | "requirementNotHeld"
                    | "scalarOffsetOverflow"
                    | "scalarOutOfRange"
                    | "selfDependency"
                    | "structuralIdentityNotLive"
                    | "targetNotLive"
                    | "trailingBytes"
                    | "truncated"
                    | "unadmitted"
                    | "unknownDependency"
                    | "unknownReference"
                    | "unknownTag"
                    | "zeroActor";
                };
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            merge: Array<{
              effectId: string;
              field: string;
              hash: string;
              kind: "text" | "count" | "doc" | "set";
              rowId: string;
              table: string;
            }>;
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
            error: { code: "EMBEDDED_REBASE" };
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            merge: Array<{
              effectId: string;
              field: string;
              hash: string;
              kind: "text" | "count" | "doc" | "set";
              rowId: string;
              table: string;
            }>;
            mutationId: string;
            outcome: "rebase";
            revisions: Array<{ revId: string; rowId: string; table: string }>;
            schedules: Array<{ id: string; ordinal: number }>;
            uploads: Array<{ ordinal: number; url: string }>;
          },
        Name
      >;
      detach: FunctionReference<
        "mutation",
        "internal",
        { rows: Array<{ rowId: string; table: string }> },
        null,
        Name
      >;
      edit: FunctionReference<
        "mutation",
        "internal",
        {
          field: string;
          group: ArrayBuffer;
          kind: "text" | "count" | "doc" | "set";
          plan: string;
          rowId: string;
          table: string;
        },
        { update: ArrayBuffer },
        Name
      >;
      hold: FunctionReference<
        "mutation",
        "internal",
        {
          checkpointId?: string;
          epoch: number;
          fieldId: string;
          reason: "restore" | "export" | "read";
          ttlMs: number;
        },
        string,
        Name
      >;
      locate: FunctionReference<
        "query",
        "internal",
        {
          container: null | { bytes: ArrayBuffer; key: string };
          field: string;
          index: number;
          kind: "text" | "count" | "doc" | "set";
          rowId: string;
          table: string;
        },
        { scalar: ArrayBuffer; value: string } | null,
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
      orphans: FunctionReference<
        "mutation",
        "internal",
        { cursor: string | null; limit: number },
        { cursor: string | null; deleted: number; isDone: boolean },
        Name
      >;
      preview: FunctionReference<
        "query",
        "internal",
        {
          field: string;
          kind: "text" | "count" | "doc" | "set";
          rowId: string;
          source:
            | { group: ArrayBuffer; plan: string }
            | { operations: number; update: ArrayBuffer };
          table: string;
        },
        any,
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
            disclosedFields?: Array<string>;
            fields: any;
            mergeFields: Array<string>;
            mergeKinds: Array<"text" | "count" | "doc" | "set">;
            openedFields?: Array<string>;
            rowId: string;
            table: string;
          }>;
          runtime: {
            contractId: "sha256:20a0be0f11e45d8c8dcec04dee723af98d42ccf5e4cf92cfa44aa8c87264a7c2";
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
          members: Array<{ rowId: string; table: string }>;
          merge: Array<{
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
            lazy?: true;
            lineage: string;
            recent?: {
              after: string | null;
              effects: Array<{
                bytes: ArrayBuffer;
                cursor: string;
                effectId: string;
                hash: string;
              }>;
            };
            rowId: string;
            table: string;
          }>;
        },
        Name
      >;
      release: FunctionReference<
        "mutation",
        "internal",
        { holdId: string },
        null,
        Name
      >;
      schedule: FunctionReference<
        "mutation",
        "internal",
        { fieldId: string; limit: number },
        null,
        Name
      >;
      writer: FunctionReference<
        "query",
        "internal",
        {
          field: string;
          kind: "text" | "count" | "doc" | "set";
          rowId: string;
          table: string;
        },
        { epoch: number; group: ArrayBuffer; lineage: ArrayBuffer },
        Name
      >;
    };
    rev: {
      create: FunctionReference<
        "mutation",
        "internal",
        {
          deleted: boolean;
          replay?: { createdAt: number; mutationId: string; ordinal: number };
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
          createdAt: number;
          deleted: boolean;
          groupId: string;
          merge: Array<{
            field: string;
            hash: string;
            kind: "text" | "count" | "doc" | "set";
          }>;
          origin:
            "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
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
        { disclose?: boolean; revId: string; rowId: string; table: string },
        {
          createdAt: number;
          deleted: boolean;
          groupId: string;
          merge: Array<{
            field: string;
            hash: string;
            kind: "text" | "count" | "doc" | "set";
          }>;
          origin:
            "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          row?: { fields: any; id: string };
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
          disclose?: boolean;
          paginationOpts: {
            cursor: string | null;
            endCursor?: string | null;
            id?: number;
            maximumBytesRead?: number;
            maximumRowsRead?: number;
            numItems: number;
          };
          where: { rowId: string; table: string };
        },
        {
          continueCursor: string;
          isDone: boolean;
          page: Array<{
            createdAt: number;
            deleted: boolean;
            groupId: string;
            merge: Array<{
              field: string;
              hash: string;
              kind: "text" | "count" | "doc" | "set";
            }>;
            origin:
              "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
            parentRevId?: string;
            revId: string;
            row?: { fields: any; id: string };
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
          createdAt: number;
          deleted: boolean;
          groupId: string;
          merge: Array<{
            field: string;
            hash: string;
            kind: "text" | "count" | "doc" | "set";
          }>;
          origin:
            "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          rowId: string;
          status: "active" | "retained";
          table: string;
          value?: any;
        },
        Name
      >;
      restoreRead: FunctionReference<
        "query",
        "internal",
        { revId: string; rowId: string; table: string },
        Array<{
          bytes: ArrayBuffer;
          field: string;
          hash: string;
          kind: "text" | "count" | "doc" | "set";
        }>,
        Name
      >;
      retain: FunctionReference<
        "mutation",
        "internal",
        {
          deleted: boolean;
          origin:
            "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
          replay?: { createdAt: number; mutationId: string; ordinal: number };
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
          createdAt: number;
          deleted: boolean;
          groupId: string;
          merge: Array<{
            field: string;
            hash: string;
            kind: "text" | "count" | "doc" | "set";
          }>;
          origin:
            "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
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
    rows: {
      changed: FunctionReference<
        "mutation",
        "internal",
        {
          rows: Array<{
            id: string;
            keys: Array<{ field: string; key: ArrayBuffer }>;
            table: string;
          }>;
        },
        null,
        Name
      >;
      close: FunctionReference<
        "mutation",
        "internal",
        { epoch: number; identity?: string; pageId: string; replicaId: string },
        boolean,
        Name
      >;
      epoch: FunctionReference<"query", "internal", {}, number, Name>;
      inbox: FunctionReference<
        "query",
        "internal",
        { epoch: number; identity?: string; replicaId: string },
        Array<string>,
        Name
      >;
      read: FunctionReference<
        "query",
        "internal",
        {
          epoch: number;
          identity?: string;
          pageIds: Array<string>;
          replicaId: string;
        },
        Array<{
          _creationTime: number;
          _id: string;
          args: any;
          boundary?: {
            rowId: string;
            values: Array<
              { field: string; value: any } | { field: string; missing: true }
            >;
          };
          cursor: string | null;
          dirty: boolean;
          edge?: ArrayBuffer | null;
          endCursor: string | null;
          epoch: number;
          hi?: ArrayBuffer;
          identity?: string;
          lo?: ArrayBuffer;
          members: Array<{ hash: string; id: string; table: string }>;
          order?: "asc" | "desc";
          query: string;
          replicaId: string;
          rows?: number;
        } | null>,
        Name
      >;
      remove: FunctionReference<
        "mutation",
        "internal",
        { identity?: string; replicaId: string },
        null,
        Name
      >;
      rotate: FunctionReference<"mutation", "internal", {}, number, Name>;
      touch: FunctionReference<
        "mutation",
        "internal",
        { table: string },
        null,
        Name
      >;
      write: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: number;
          identity?: string;
          pages: Array<{
            args: any;
            boundary?: {
              rowId: string;
              values: Array<
                { field: string; value: any } | { field: string; missing: true }
              >;
            };
            cursor: string | null;
            dirty: boolean;
            edge?: ArrayBuffer | null;
            endCursor: string | null;
            hi?: ArrayBuffer;
            holders: Array<{
              hi: ArrayBuffer;
              lo: ArrayBuffer;
              table: string;
              topic: ArrayBuffer;
            }>;
            lo?: ArrayBuffer;
            members: Array<{ hash: string; id: string; table: string }>;
            order?: "asc" | "desc";
            query: string;
            rows?: number;
            shapes: Array<{
              fields: Array<string>;
              index: string;
              length: number;
              table: string;
            }>;
          }>;
          replaces?: string;
          replicaId: string;
        },
        Array<string>,
        Name
      >;
    };
  };
