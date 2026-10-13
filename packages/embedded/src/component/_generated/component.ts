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
      bind: FunctionReference<
        "mutation",
        "internal",
        {
          request: {
            creationTime: number;
            identity?: string;
            localStorageId: string;
            replicaId: string;
            sha256: string;
            size: number;
            storageId: string;
          };
        },
        string,
        Name
      >;
      causalReads: FunctionReference<
        "query",
        "internal",
        {
          limit: number;
          reads: Array<{
            cursor: bigint | null;
            field: string;
            rowId: string;
            table: string;
          }>;
        },
        Array<
          | {
              checkpoint?: {
                bytes: number;
                hash: ArrayBuffer;
                id: string;
                throughCursor?: bigint;
              };
              kind: "stale";
            }
          | {
              checkpoint?: {
                bytes: number;
                hash: ArrayBuffer;
                id: string;
                throughCursor?: bigint;
              };
              continueCursor: bigint | null;
              effects: Array<{
                bytes: ArrayBuffer;
                cursor: bigint;
                effectId: ArrayBuffer;
                hash: ArrayBuffer;
                learned?: ArrayBuffer;
              }>;
              isDone: boolean;
            }
        >,
        Name
      >;
      checkpointReads: FunctionReference<
        "query",
        "internal",
        {
          chunks: number;
          limit: number;
          reads: Array<{
            checkpointId: string;
            cursor: { chunk: number } | { commit: bigint } | null;
            field: string;
            rowId: string;
            table: string;
          }>;
        },
        Array<
          | {
              checkpoint?: {
                bytes: number;
                hash: ArrayBuffer;
                id: string;
                throughCursor?: bigint;
              };
              kind: "stale";
            }
          | {
              checkpoint: {
                bytes: number;
                hash: ArrayBuffer;
                id: string;
                throughCursor?: bigint;
              };
              chunks: Array<{
                bytes: ArrayBuffer;
                hash: ArrayBuffer;
                ordinal: number;
              }>;
              continueCursor: { chunk: number } | { commit: bigint } | null;
              effects: Array<{
                bytes: ArrayBuffer;
                cursor: bigint;
                effectId: ArrayBuffer;
                hash: ArrayBuffer;
                learned?: ArrayBuffer;
              }>;
              isDone: boolean;
            }
        >,
        Name
      >;
      copy: FunctionReference<
        "mutation",
        "internal",
        {
          rows: Array<{
            fields: Array<string>;
            lineage?: string;
            render: Array<string>;
            rowId: string;
            shapes?: any;
            table: string;
            values?: any;
          }>;
        },
        Array<{
          fields: Array<{
            cursor?: bigint;
            field: string;
            lineage: ArrayBuffer;
          }>;
          lineage?: string;
          rowId: string;
          table: string;
          values: any;
        }>,
        Name
      >;
      cut: FunctionReference<
        "query",
        "internal",
        {
          field: string;
          kind: "text" | "count" | "doc" | "set";
          rowId: string;
          shape?: any;
          table: string;
          update?: ArrayBuffer;
        },
        {
          stale?: boolean;
          structure?: {
            carried: any;
            lineage: ArrayBuffer;
            placements: any;
            table: any;
          };
          value: any;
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
          plan: ArrayBuffer;
          rowId: string;
          table: string;
        },
        { update: ArrayBuffer },
        Name
      >;
      forget: FunctionReference<
        "mutation",
        "internal",
        { storageId: string },
        null,
        Name
      >;
      hosted: FunctionReference<
        "query",
        "internal",
        { rows: Array<{ lineage: string; table: string }> },
        Array<string | null>,
        Name
      >;
      lineages: FunctionReference<
        "query",
        "internal",
        { rows: Array<{ id: string; table: string }> },
        Array<string>,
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
          rows: Array<{
            fields: Array<string>;
            rowId: string;
            shapes?: any;
            table: string;
          }>;
        },
        Array<{ rowId: string; table: string; values: any }>,
        Name
      >;
      mirror: FunctionReference<
        "query",
        "internal",
        {
          rows: Array<{
            fields: Array<string>;
            render: Array<string>;
            rowId: string;
            shapes?: any;
            table: string;
          }>;
        },
        Array<{
          fields: Array<{
            cursor?: bigint;
            field: string;
            lineage: ArrayBuffer;
          }>;
          lineage?: string;
          rowId: string;
          table: string;
          values: any;
        }>,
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
            | { group: ArrayBuffer; plan: ArrayBuffer }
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
      reserve: FunctionReference<
        "mutation",
        "internal",
        {
          request: {
            identity?: string;
            localStorageId: string;
            replicaId: string;
            sha256: string;
            size: number;
          };
        },
        string | null,
        Name
      >;
      scalars: FunctionReference<
        "query",
        "internal",
        {
          field: string;
          indexes: Array<number>;
          kind: "text" | "count" | "doc" | "set";
          rowId: string;
          table: string;
          update: ArrayBuffer;
        },
        Array<ArrayBuffer | null>,
        Name
      >;
      write: FunctionReference<
        "mutation",
        "internal",
        {
          document?: any;
          field: string;
          kind: "text" | "count" | "doc" | "set";
          rowId: string;
          shape?: any;
          table: string;
          value: any;
        },
        { update?: ArrayBuffer; value?: any },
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
        { group: ArrayBuffer; lineage: ArrayBuffer },
        Name
      >;
    };
    replay: {
      commit: FunctionReference<
        "mutation",
        "internal",
        {
          request:
            | {
                changed: Array<{
                  id: string;
                  keys: Array<{ field: string; key: ArrayBuffer }>;
                  table: string;
                }>;
                changes: Array<
                  | {
                      fields: any;
                      lineage?: string;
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
                copies: Array<{
                  fields: Array<string>;
                  lineage?: string;
                  render: Array<string>;
                  rowId: string;
                  shapes?: any;
                  table: string;
                  values?: any;
                }>;
                fingerprint: string;
                identity?: string;
                identityKey: string;
                kind: "apply";
                lineages?: Array<{ lineage: string; ordinal: number }>;
                logicalFingerprint: string;
                merge: Array<{
                  effectId: ArrayBuffer;
                  field: string;
                  hash: ArrayBuffer;
                  intent:
                    | { op: "merge" }
                    | { op: "initialize"; shape?: any; value: any };
                  kind: "text" | "count" | "doc" | "set";
                  payload: ArrayBuffer;
                  rowId: string;
                  table: string;
                }>;
                replayId: string;
                replicaId: string;
                replicaRoot: string;
                runtime: {
                  contractId: "sha256:a6cb344607813420bf84451f1c761b8127d42bd1e1c749ffab646609806e2536";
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
                  revisions: Array<{ ordinal: number; revId: string }>;
                  schedules: Array<{ id: string; ordinal: number }>;
                  uploads: Array<{ ordinal: number; url: string }>;
                };
                tokenHash: string;
                witnesses: Array<{
                  cursor?: bigint;
                  field: string;
                  genesis: boolean;
                  rowId: string;
                  table: string;
                }>;
              }
            | {
                changes: Array<
                  | {
                      fields: any;
                      lineage?: string;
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
                replayId: string;
                replicaId: string;
                runtime: {
                  contractId: "sha256:a6cb344607813420bf84451f1c761b8127d42bd1e1c749ffab646609806e2536";
                  moduleGraphHash: string;
                  schemaHash: string;
                };
                settlement:
                  | {
                      error:
                        | {
                            code: "EMBEDDED_REJECTED";
                            data?: any;
                            reason?: string;
                          }
                        | {
                            code: "EMBEDDED_INADMISSIBLE";
                            reason?: string;
                            refusal:
                              | "actorChain"
                              | "actorMismatch"
                              | "containerKindMismatch"
                              | "contextMismatch"
                              | "crossContainerReference"
                              | "declaredLengthMismatch"
                              | "dependencyCycle"
                              | "duplicateIdentity"
                              | "emptyGroup"
                              | "foreignField"
                              | "intentMismatch"
                              | "invalidTextMarkRange"
                              | "invalidUtf8"
                              | "limitExceeded"
                              | "memberSchemaMismatch"
                              | "nonCanonical"
                              | "noncausalReference"
                              | "ownerNotUnique"
                              | "ownershipCycle"
                              | "referenceKindMismatch"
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
                      revisions: Array<{ ordinal: number; revId: string }>;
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
                      revisions: Array<{ ordinal: number; revId: string }>;
                      schedules: Array<{ id: string; ordinal: number }>;
                      uploads: Array<{ ordinal: number; url: string }>;
                    };
                tokenHash: string;
              };
        },
        {
          mirror: Array<{
            fields: Array<{
              cursor?: bigint;
              field: string;
              lineage: ArrayBuffer;
            }>;
            lineage?: string;
            rowId: string;
            table: string;
            values: any;
          }>;
          settlement:
            | {
                authoritative: Array<
                  | {
                      fields: any;
                      lineage?: string;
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
                inserts: Array<{ id: string; ordinal: number; table: string }>;
                merge: Array<{
                  effectId: ArrayBuffer;
                  field: string;
                  hash: ArrayBuffer;
                  kind: "text" | "count" | "doc" | "set";
                  rowId: string;
                  table: string;
                }>;
                mutationId: string;
                outcome: "applied";
                result: any;
                revisions: Array<{ ordinal: number; revId: string }>;
                schedules: Array<{ id: string; ordinal: number }>;
                uploads: Array<{ ordinal: number; url: string }>;
              }
            | {
                authoritative: Array<
                  | {
                      fields: any;
                      lineage?: string;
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
                error:
                  | { code: "EMBEDDED_REJECTED"; data?: any; reason?: string }
                  | {
                      code: "EMBEDDED_INADMISSIBLE";
                      reason?: string;
                      refusal:
                        | "actorChain"
                        | "actorMismatch"
                        | "containerKindMismatch"
                        | "contextMismatch"
                        | "crossContainerReference"
                        | "declaredLengthMismatch"
                        | "dependencyCycle"
                        | "duplicateIdentity"
                        | "emptyGroup"
                        | "foreignField"
                        | "intentMismatch"
                        | "invalidTextMarkRange"
                        | "invalidUtf8"
                        | "limitExceeded"
                        | "memberSchemaMismatch"
                        | "nonCanonical"
                        | "noncausalReference"
                        | "ownerNotUnique"
                        | "ownershipCycle"
                        | "referenceKindMismatch"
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
                  effectId: ArrayBuffer;
                  field: string;
                  hash: ArrayBuffer;
                  kind: "text" | "count" | "doc" | "set";
                  rowId: string;
                  table: string;
                }>;
                mutationId: string;
                outcome: "rejected";
                revisions: Array<{ ordinal: number; revId: string }>;
                schedules: Array<{ id: string; ordinal: number }>;
                uploads: Array<{ ordinal: number; url: string }>;
              }
            | {
                authoritative: Array<
                  | {
                      fields: any;
                      lineage?: string;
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
                error: { code: "EMBEDDED_REBASE" };
                inserts: Array<{ id: string; ordinal: number; table: string }>;
                merge: Array<{
                  effectId: ArrayBuffer;
                  field: string;
                  hash: ArrayBuffer;
                  kind: "text" | "count" | "doc" | "set";
                  rowId: string;
                  table: string;
                }>;
                mutationId: string;
                outcome: "rebase";
                revisions: Array<{ ordinal: number; revId: string }>;
                schedules: Array<{ id: string; ordinal: number }>;
                uploads: Array<{ ordinal: number; url: string }>;
              };
        },
        Name
      >;
      prepare: FunctionReference<
        "query",
        "internal",
        {
          after?: string;
          cuts: Array<{
            field: string;
            kind: "text" | "count" | "doc" | "set";
            rowId: string;
            shape?: any;
            table: string;
            update?: ArrayBuffer;
          }>;
          identity?: string;
          mutationId: string;
          replayId: string;
          rows: Array<{
            fields: Array<string>;
            render: Array<string>;
            rowId: string;
            shapes?: any;
            table: string;
          }>;
        },
        {
          behind: boolean;
          cuts: Array<
            | {
                cut: {
                  stale?: boolean;
                  structure?: {
                    carried: any;
                    lineage: ArrayBuffer;
                    placements: any;
                    table: any;
                  };
                  value: any;
                };
              }
            | { refusal: string }
          >;
          rows: Array<{
            fields: Array<{
              cursor?: bigint;
              field: string;
              lineage: ArrayBuffer;
            }>;
            lineage?: string;
            rowId: string;
            table: string;
            values: any;
          }>;
          settled: boolean;
        },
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
          revId?: string;
          rowId: string;
          table: string;
          value?: any;
        },
        {
          createdAt: number;
          deleted: boolean;
          groupId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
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
          origin: "savepoint" | "rejected" | "displaced" | "delete";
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
          where: { lineage?: string; rowId: string; table: string };
        },
        {
          continueCursor: string;
          isDone: boolean;
          page: Array<{
            createdAt: number;
            deleted: boolean;
            groupId: string;
            origin: "savepoint" | "rejected" | "displaced" | "delete";
            parentRevId?: string;
            revId: string;
            row?: { fields: any; id: string };
            rowId: string;
            status: "active" | "retained";
            table: string;
            value?: any;
          }>;
          pageStatus?: "SplitRecommended" | "SplitRequired" | null;
          splitCursor?: string | null;
        },
        Name
      >;
      remove: FunctionReference<
        "mutation",
        "internal",
        { revId: string; rowId: string; table: string },
        null,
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
          origin: "savepoint" | "rejected" | "displaced" | "delete";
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
          deleted: boolean;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
          replay?: { createdAt: number; mutationId: string; ordinal: number };
          revId?: string;
          rowId: string;
          table: string;
          value?: any;
        },
        {
          createdAt: number;
          deleted: boolean;
          groupId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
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
      redeem: FunctionReference<
        "mutation",
        "internal",
        {
          digest: string;
          epoch: number;
          grant: string;
          identity?: string;
          replicaId: string;
        },
        boolean,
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
      sign: FunctionReference<
        "query",
        "internal",
        { digest: string; epoch: number; identity?: string; replicaId: string },
        string | null,
        Name
      >;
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
          grant?: string;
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
    sequencer: {
      ahead: FunctionReference<
        "query",
        "internal",
        {
          bases: Array<{ base: number; ref: string }>;
          pending: Array<number>;
          rows: Array<{
            fields: Array<{ field: string; kind?: any }>;
            rowId: string;
            table: string;
          }>;
          writer: ArrayBuffer;
        },
        Array<{
          fields: Array<{
            base: {
              base: number;
              fixes?: ArrayBuffer;
              needs: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
            };
            field: string;
            ref: string;
          }>;
          lineage: string;
          rowId: string;
          table: string;
        }>,
        Name
      >;
      close: FunctionReference<
        "mutation",
        "internal",
        { cap?: string; hold: string; identity?: string },
        null,
        Name
      >;
      create: FunctionReference<
        "mutation",
        "internal",
        { field: string; kind?: any },
        null,
        Name
      >;
      disclose: FunctionReference<
        "query",
        "internal",
        { field: string; identity?: string },
        { cap: string; seq: number },
        Name
      >;
      enqueue: FunctionReference<
        "mutation",
        "internal",
        {
          acked: number;
          effects?: {
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            revisions: Array<{ ordinal: number; revId: string }>;
            schedules: Array<{ id: string; ordinal: number }>;
            uploads: Array<{ ordinal: number; url: string }>;
          };
          inserted: Array<{
            id: string;
            lineage: string;
            ordinal: number;
            table: string;
          }>;
          push: {
            args: any;
            deployment: string;
            functionName: string;
            idPaths: any;
            inserts: any;
            localSchedules: any;
            logicalFingerprint: string;
            mutationId: number;
            mutationTime: number;
            randomSeed: ArrayBuffer;
            replicaId: string;
            revisionCheckpoints: any;
            runtime: string;
            uploads: any;
          };
          record: ArrayBuffer;
          writer: ArrayBuffer;
          writes: Array<{
            base?: {
              base: number;
              fixes?: ArrayBuffer;
              needs: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
            };
            field: string;
            kind?: any;
            written: any;
          }>;
        },
        {
          clock?: number;
          effects?: {
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            revisions: Array<{ ordinal: number; revId: string }>;
            schedules: Array<{ id: string; ordinal: number }>;
            uploads: Array<{ ordinal: number; url: string }>;
          };
          error?: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
          handle?: string;
          outcome:
            | "merge"
            | "head"
            | "none"
            | "rejected"
            | "limitExceeded"
            | "reclaimed"
            | "acked"
            | "out-of-order"
            | "clock";
          readyThrough: number;
          seq: number;
        },
        Name
      >;
      feed: FunctionReference<
        "query",
        "internal",
        {
          after: number;
          cap?: string;
          field: string;
          identity?: string;
          limit: number;
          seq: number;
        },
        {
          capability: { cap: string; seq: number };
          entries: Array<ArrayBuffer>;
          seq: number;
        },
        Name
      >;
      hosted: FunctionReference<
        "query",
        "internal",
        {
          rows: Array<{
            fields: Array<{ field: string; kind?: any }>;
            rowId: string;
            table: string;
          }>;
        },
        Array<{
          fields: Array<{
            base: {
              base: number;
              fixes?: ArrayBuffer;
              needs: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
            };
            field: string;
            ref: string;
          }>;
          lineage: string;
          rowId: string;
          table: string;
        }>,
        Name
      >;
      lineages: FunctionReference<
        "query",
        "internal",
        { rows: Array<{ id: string; table: string }> },
        Array<string>,
        Name
      >;
      named: FunctionReference<
        "query",
        "internal",
        { rows: Array<{ lineage: string; table: string }> },
        Array<string | null>,
        Name
      >;
      open: FunctionReference<
        "mutation",
        "internal",
        {
          cap?: string;
          field: string;
          identity?: string;
          pending: Array<number>;
          seq: number;
          writer: ArrayBuffer;
        },
        {
          capability: { cap: string; seq: number };
          count: number;
          held: Array<number>;
          hold: string;
          root: ArrayBuffer;
          seq: number;
        },
        Name
      >;
      prepare: FunctionReference<
        "query",
        "internal",
        {
          records: Array<{
            bases: Array<{ base: number; ref: string }>;
            pending: Array<number>;
            push: {
              args: any;
              deployment: string;
              functionName: string;
              idPaths: any;
              inserts: any;
              localSchedules: any;
              logicalFingerprint: string;
              mutationId: number;
              mutationTime: number;
              randomSeed: ArrayBuffer;
              replicaId: string;
              revisionCheckpoints: any;
              runtime: string;
              uploads: any;
            };
            record: ArrayBuffer;
            rows: Array<{
              fields: Array<{ field: string; kind?: any }>;
              rowId: string;
              table: string;
            }>;
          }>;
          writer: ArrayBuffer;
        },
        {
          answers: Array<null | {
            clock?: number;
            effects?: {
              inserts: Array<{ id: string; ordinal: number; table: string }>;
              revisions: Array<{ ordinal: number; revId: string }>;
              schedules: Array<{ id: string; ordinal: number }>;
              uploads: Array<{ ordinal: number; url: string }>;
            };
            error?: {
              code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
              data?: any;
              reason?: string;
              refusal?: "limitExceeded";
            };
            handle?: string;
            outcome:
              | "merge"
              | "head"
              | "none"
              | "rejected"
              | "limitExceeded"
              | "reclaimed"
              | "acked"
              | "out-of-order"
              | "clock";
            readyThrough: number;
            seq: number;
          }>;
          reads: Array<
            Array<{
              fields: Array<{
                base: {
                  base: number;
                  fixes?: ArrayBuffer;
                  needs: number;
                  state?: ArrayBuffer;
                  text?: string;
                  token: string;
                };
                field: string;
                ref: string;
              }>;
              lineage: string;
              rowId: string;
              table: string;
            }>
          >;
        },
        Name
      >;
      read: FunctionReference<
        "query",
        "internal",
        { after: number; cap?: string; hold: string; identity?: string },
        { done: boolean; next: number; pages: Array<ArrayBuffer> },
        Name
      >;
      refuse: FunctionReference<
        "mutation",
        "internal",
        {
          acked: number;
          error?: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
          outcome: "rejected" | "limitExceeded";
          push: {
            args: any;
            deployment: string;
            functionName: string;
            idPaths: any;
            inserts: any;
            localSchedules: any;
            logicalFingerprint: string;
            mutationId: number;
            mutationTime: number;
            randomSeed: ArrayBuffer;
            replicaId: string;
            revisionCheckpoints: any;
            runtime: string;
            uploads: any;
          };
          record: ArrayBuffer;
          writer: ArrayBuffer;
        },
        {
          clock?: number;
          effects?: {
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            revisions: Array<{ ordinal: number; revId: string }>;
            schedules: Array<{ id: string; ordinal: number }>;
            uploads: Array<{ ordinal: number; url: string }>;
          };
          error?: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
          handle?: string;
          outcome:
            | "merge"
            | "head"
            | "none"
            | "rejected"
            | "limitExceeded"
            | "reclaimed"
            | "acked"
            | "out-of-order"
            | "clock";
          readyThrough: number;
          seq: number;
        },
        Name
      >;
      render: FunctionReference<
        "query",
        "internal",
        {
          identity?: string;
          rows: Array<{
            fields: Array<{ field: string; kind?: any }>;
            rowId: string;
            table: string;
          }>;
        },
        Array<{
          fields: Array<{
            cap?: string;
            field: string;
            ref: string;
            seq?: number;
            value?: any;
          }>;
          lineage: string;
        }>,
        Name
      >;
      seed: FunctionReference<
        "mutation",
        "internal",
        { chars: number; field: string; run: number },
        { count: number; pages: number },
        Name
      >;
      stats: FunctionReference<
        "query",
        "internal",
        { field: string },
        null | {
          count: number;
          dropped: number;
          floor: number;
          level: null | number;
          pages: number;
          reused: number;
          root: ArrayBuffer;
          seq: number;
          stored: number;
          written: number;
        },
        Name
      >;
      write: FunctionReference<
        "mutation",
        "internal",
        {
          writes: Array<{
            base?: {
              base: number;
              fixes?: ArrayBuffer;
              needs: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
            };
            field: string;
            kind?: any;
            written: any;
          }>;
        },
        null,
        Name
      >;
    };
  };
