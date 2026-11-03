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
    contracts: {
      epoch: FunctionReference<
        "query",
        "internal",
        {},
        { first: boolean; id: string } | null,
        Name
      >;
      read: FunctionReference<
        "query",
        "internal",
        {},
        "current" | "resetting" | "stalled" | "stale",
        Name
      >;
      reset: FunctionReference<
        "mutation",
        "internal",
        {
          declared: Array<{
            field: string;
            kind: any;
            searched: boolean;
            table: string;
          }>;
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
        },
        null,
        Name
      >;
    };
    protocol: {
      bases: FunctionReference<
        "query",
        "internal",
        {
          id: string;
          rows: Array<{ fields: Array<string>; rowId: string; table: string }>;
        },
        Array<{
          fields: Array<{
            base: {
              base: number;
              fixes?: ArrayBuffer;
              folded?: number;
              frame?: ArrayBuffer;
              head?: {
                _creationTime: number;
                _id: string;
                carried?: ArrayBuffer;
                count: number;
                dropped: number;
                droppedAt?: number;
                field: string;
                kind?: any;
                last?: { seq: number; writer: string };
                lineage?: string;
                lists?: ArrayBuffer;
                mark?: ArrayBuffer;
                name?: string;
                pages?: number;
                prior: number;
                rendered?: {
                  counts?: Array<number>;
                  json?: boolean;
                  next?: number;
                  parts?: Array<number>;
                  shapes?: Array<number>;
                  text?: string;
                };
                root?: ArrayBuffer;
                roots?: ArrayBuffer;
                rowId?: string;
                search?: { field: string; id: string; table: string };
                seq: number;
                shown?: { bytes: number; rows: number };
                stored?: { bytes: number; rows: number };
                swept?: number;
                table?: string;
                tops?: ArrayBuffer;
              };
              json?: string;
              marks?: Array<{
                from: number;
                key: string;
                to: number;
                value: any;
              }>;
              needs: number;
              pin?: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
              value?: any;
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
      bind: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: string | null;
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
      carried: FunctionReference<
        "query",
        "internal",
        { identity?: string; replicaId: string; storageIds: Array<string> },
        Array<{ sha256: string; size: number; storageId: string } | null>,
        Name
      >;
      checkpoint: FunctionReference<
        "query",
        "internal",
        { id: string; ordinal: number },
        | null
        | {
            operation: "create" | "retain";
            ordinal: number;
            rowId: string;
            table: string;
          }
        | {
            operation: "restore";
            ordinal: number;
            revision: {
              code?:
                | "EMBEDDED_REJECTED"
                | "EMBEDDED_INADMISSIBLE"
                | "EMBEDDED_REPLAY_RECLAIMED";
              createdAt: number;
              data?: any;
              deleted: boolean;
              mutationId: string;
              origin: "savepoint" | "rejected" | "displaced" | "delete";
              parentRevId?: string;
              revId: string;
              rowId: string;
              status: "active" | "retained";
              table: string;
              value?: any;
            };
            rowId: string;
            table: string;
          },
        Name
      >;
      drain: FunctionReference<
        "query",
        "internal",
        { id: string },
        {
          effects: Array<{
            checkpoint?: number;
            id: string;
            kind: "schedule" | "upload" | "named";
            ordinal: number;
          }>;
          heads: Array<{
            edit?: true;
            field: string;
            id: string;
            order: number;
            rowId: string;
            stamp: number;
            table: string;
          }>;
          rows: Array<{
            insert?: number;
            inserted: boolean;
            order: number;
            plain: boolean;
            rowId: string;
            table: string;
          }>;
        },
        Name
      >;
      flush: FunctionReference<
        "mutation",
        "internal",
        {
          flush: {
            bases: Array<{
              fields: Array<{
                base: {
                  base: number;
                  fixes?: ArrayBuffer;
                  folded?: number;
                  frame?: ArrayBuffer;
                  head?: {
                    _creationTime: number;
                    _id: string;
                    carried?: ArrayBuffer;
                    count: number;
                    dropped: number;
                    droppedAt?: number;
                    field: string;
                    kind?: any;
                    last?: { seq: number; writer: string };
                    lineage?: string;
                    lists?: ArrayBuffer;
                    mark?: ArrayBuffer;
                    name?: string;
                    pages?: number;
                    prior: number;
                    rendered?: {
                      counts?: Array<number>;
                      json?: boolean;
                      next?: number;
                      parts?: Array<number>;
                      shapes?: Array<number>;
                      text?: string;
                    };
                    root?: ArrayBuffer;
                    roots?: ArrayBuffer;
                    rowId?: string;
                    search?: { field: string; id: string; table: string };
                    seq: number;
                    shown?: { bytes: number; rows: number };
                    stored?: { bytes: number; rows: number };
                    swept?: number;
                    table?: string;
                    tops?: ArrayBuffer;
                  };
                  json?: string;
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  needs: number;
                  pin?: number;
                  state?: ArrayBuffer;
                  text?: string;
                  token: string;
                  value?: any;
                };
                field: string;
                ref: string;
              }>;
              lineage: string;
              rowId: string;
              table: string;
            }>;
            counters: {
              checkpoint: number;
              files: number;
              flushes: number;
              inserts: number;
              named: number;
              order: number;
              schedules: number;
              uploads: number;
            };
            effects: Array<{
              checkpoint?: number;
              id: string;
              kind: "schedule" | "upload" | "named";
              ordinal: number;
            }>;
            rows: Array<{
              insert?: number;
              inserted: boolean;
              order: number;
              plain: boolean;
              rowId: string;
              table: string;
            }>;
            stamp: number;
            values: Array<{
              edit?: true;
              field: string;
              order: number;
              rowId: string;
              table: string;
              value: any;
            }>;
          };
          id: string;
        },
        null,
        Name
      >;
      forget: FunctionReference<
        "mutation",
        "internal",
        { storageId: string },
        null,
        Name
      >;
      heads: FunctionReference<
        "query",
        "internal",
        { id: string; rows: Array<{ rowId: string; table: string }> },
        Array<{
          edit?: true;
          field: string;
          id: string;
          order: number;
          rowId: string;
          stamp: number;
          table: string;
        }>,
        Name
      >;
      join: FunctionReference<
        "mutation",
        "internal",
        {
          counters: {
            checkpoint: number;
            files: number;
            flushes: number;
            inserts: number;
            named: number;
            order: number;
            schedules: number;
            uploads: number;
          };
          replay?: {
            bases: Array<{
              base: number;
              cap?: { cap: string; seq: number };
              ref: string;
            }>;
            checkpoints: Array<
              | {
                  operation: "create" | "retain";
                  ordinal: number;
                  rowId: string;
                  table: string;
                }
              | {
                  operation: "restore";
                  ordinal: number;
                  revision: {
                    code?:
                      | "EMBEDDED_REJECTED"
                      | "EMBEDDED_INADMISSIBLE"
                      | "EMBEDDED_REPLAY_RECLAIMED";
                    createdAt: number;
                    data?: any;
                    deleted: boolean;
                    mutationId: string;
                    origin: "savepoint" | "rejected" | "displaced" | "delete";
                    parentRevId?: string;
                    revId: string;
                    rowId: string;
                    status: "active" | "retained";
                    table: string;
                    value?: any;
                  };
                  rowId: string;
                  table: string;
                }
            >;
            counter: number;
            files: Array<{
              sha256: string;
              size: number;
              storageId: string;
            } | null>;
            mutationTime: number;
            randomSeed: string;
            since: number;
            writer: ArrayBuffer;
          };
        },
        string,
        Name
      >;
      joined: FunctionReference<
        "query",
        "internal",
        { id: string },
        null | {
          counters: {
            checkpoint: number;
            files: number;
            flushes: number;
            inserts: number;
            named: number;
            order: number;
            schedules: number;
            uploads: number;
          };
          replay?: {
            counter: number;
            files: Array<{
              sha256: string;
              size: number;
              storageId: string;
            } | null>;
            mutationTime: number;
            randomSeed: string;
          };
        },
        Name
      >;
      leave: FunctionReference<
        "mutation",
        "internal",
        { id: string },
        null,
        Name
      >;
      reserve: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: string | null;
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
      shown: FunctionReference<
        "query",
        "internal",
        {
          fields: Array<string>;
          identity?: string;
          replicaId: string;
          replicaRoot: string;
        },
        Array<{ field: string; seq: number }>,
        Name
      >;
      values: FunctionReference<
        "query",
        "internal",
        { id: string; ids: Array<string> },
        Array<any>,
        Name
      >;
    };
    receipts: {
      refuse: FunctionReference<
        "mutation",
        "internal",
        {
          acked: number;
          epoch: string | null;
          error: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
          identity?: string;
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
          root: string;
          stood: Array<{ field: string; needs: number }>;
          writer: ArrayBuffer;
        },
        {
          admitted: boolean;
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
          follow?: Array<{ cap: string; field: string; seq: number }>;
          handle?: string;
          heads?: Array<{ field: string; seq: number }>;
          outcome:
            | "merge"
            | "head"
            | "none"
            | "rejected"
            | "limitExceeded"
            | "reclaimed"
            | "acked"
            | "out-of-order"
            | "clock"
            | "unbound";
          readyThrough: number;
          seq: number;
        },
        Name
      >;
      settle: FunctionReference<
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
          epoch: string | null;
          identity?: string;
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
          root: string;
          stood: Array<{ field: string; needs: number }>;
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
          follow?: Array<{ cap: string; field: string; seq: number }>;
          handle?: string;
          heads?: Array<{ field: string; seq: number }>;
          outcome:
            | "merge"
            | "head"
            | "none"
            | "rejected"
            | "limitExceeded"
            | "reclaimed"
            | "acked"
            | "out-of-order"
            | "clock"
            | "unbound";
          queued: boolean;
          readyThrough: number;
          seq: number;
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
          code?:
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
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
          code?:
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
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
            code?:
              | "EMBEDDED_REJECTED"
              | "EMBEDDED_INADMISSIBLE"
              | "EMBEDDED_REPLAY_RECLAIMED";
            createdAt: number;
            data?: any;
            deleted: boolean;
            mutationId: string;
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
          code?:
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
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
          code?:
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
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
      acknowledge: FunctionReference<
        "mutation",
        "internal",
        {
          era: number;
          identity?: string;
          pages: Array<{
            base: number;
            changed: Array<{ hash: string; rowId: string; table: string }>;
            pageId: string;
            removed: Array<{ rowId: string; table: string }>;
            result?: string;
          }>;
          replicaId: string;
        },
        { acknowledged: number; era: number },
        Name
      >;
      close: FunctionReference<
        "mutation",
        "internal",
        {
          era: number;
          identity?: string;
          pageIds: Array<string>;
          replicaId: string;
        },
        { closed: Array<string>; era: number },
        Name
      >;
      era: FunctionReference<"query", "internal", {}, number, Name>;
      hold: FunctionReference<
        "mutation",
        "internal",
        {
          era: number;
          groups: Array<{
            digest: string;
            pages: Array<{
              args: any;
              base: number;
              boundary?: {
                rowId: string;
                values: Array<
                  | { field: string; value: any }
                  | { field: string; missing: true }
                >;
              };
              built?: Array<string>;
              cursor: string | null;
              dirty: boolean;
              edge?: ArrayBuffer | null;
              endCursor: string | null;
              hi?: ArrayBuffer;
              lo?: ArrayBuffer;
              members?: Array<{ hash?: string; id: string; table: string }>;
              order?: "asc" | "desc";
              outlined?: Array<string>;
              pin?: {
                rowId: string;
                values: Array<
                  | { field: string; value: any }
                  | { field: string; missing: true }
                >;
              };
              query: string;
              result?: string;
              returned?: Array<string>;
              rows?: number;
            }>;
            replaces?: string;
          }>;
          identity?: string;
          pins: Array<{
            capability?: { cap: string; seq: number };
            field: string;
            seq?: number;
          }>;
          replicaId: string;
        },
        {
          era: number;
          groups: Array<Array<string> | "closed">;
          pinned: Array<null | {
            code: "EMBEDDED_INVALID_ARGUMENT";
            refusal:
              "capabilityMissing" | "capabilityForeign" | "capabilityStale";
          }>;
        },
        Name
      >;
      read: FunctionReference<
        "query",
        "internal",
        {
          era: number;
          identity?: string;
          pageIds: Array<string>;
          replicaId: string;
        },
        {
          era: number;
          pages: Array<{
            _creationTime: number;
            _id: string;
            args: any;
            base: number;
            boundary?: {
              rowId: string;
              values: Array<
                { field: string; value: any } | { field: string; missing: true }
              >;
            };
            buckets: number;
            built?: Array<string>;
            cursor: string | null;
            dirty: boolean;
            edge?: ArrayBuffer | null;
            endCursor: string | null;
            era: number;
            hi?: ArrayBuffer;
            identity?: string;
            lo?: ArrayBuffer;
            members: Array<{ hash: string; id: string; table: string }>;
            order?: "asc" | "desc";
            outlined?: Array<string>;
            pin?: {
              rowId: string;
              values: Array<
                { field: string; value: any } | { field: string; missing: true }
              >;
            };
            query: string;
            redeemed?: { grant: string; pages: Array<string> };
            replicaId: string;
            result?: string;
            returned?: Array<string>;
            rows?: number;
          } | null>;
        },
        Name
      >;
      remove: FunctionReference<
        "mutation",
        "internal",
        {
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          identity?: string;
          replicaId: string;
        },
        null,
        Name
      >;
      render: FunctionReference<
        "query",
        "internal",
        {
          built: Array<string>;
          carry?: {
            ids: Array<{ field: string; table: string; tables: Array<string> }>;
            writer: ArrayBuffer;
          };
          identity?: string;
          outlined?: Array<string>;
          returned?: Array<string>;
          rows: Array<{
            fields: Array<{ field: string; kind?: any; optional?: boolean }>;
            lineage?: string;
            rowId: string;
            table: string;
          }>;
        },
        {
          rows: Array<{
            fields: Array<{
              cap?: string;
              field: string;
              lazy?: Array<{ at: string; list: boolean }>;
              opened?: ArrayBuffer;
              ref: string;
              seq?: number;
              value?: any;
            }>;
            lineage: string;
          }>;
          short?: string;
          used: Record<string, number>;
        },
        Name
      >;
      rotate: FunctionReference<"mutation", "internal", {}, number, Name>;
    };
    sequencer: {
      ahead: FunctionReference<
        "query",
        "internal",
        {
          from:
            | {
                bases: Array<{
                  base: number;
                  cap?: { cap: string; seq: number };
                  ref: string;
                }>;
                counter: number;
                since: number;
                writer: ArrayBuffer;
              }
            | { join: string };
          heads: Array<{ ref: string; seq: number }>;
          rows: Array<{
            fields: Array<{ field: string; kind?: any; optional?: boolean }>;
            rowId: string;
            table: string;
          }>;
        },
        Array<{
          fields: Array<{
            base: {
              base: number;
              fixes?: ArrayBuffer;
              folded?: number;
              frame?: ArrayBuffer;
              head?: {
                _creationTime: number;
                _id: string;
                carried?: ArrayBuffer;
                count: number;
                dropped: number;
                droppedAt?: number;
                field: string;
                kind?: any;
                last?: { seq: number; writer: string };
                lineage?: string;
                lists?: ArrayBuffer;
                mark?: ArrayBuffer;
                name?: string;
                pages?: number;
                prior: number;
                rendered?: {
                  counts?: Array<number>;
                  json?: boolean;
                  next?: number;
                  parts?: Array<number>;
                  shapes?: Array<number>;
                  text?: string;
                };
                root?: ArrayBuffer;
                roots?: ArrayBuffer;
                rowId?: string;
                search?: { field: string; id: string; table: string };
                seq: number;
                shown?: { bytes: number; rows: number };
                stored?: { bytes: number; rows: number };
                swept?: number;
                table?: string;
                tops?: ArrayBuffer;
              };
              json?: string;
              marks?: Array<{
                from: number;
                key: string;
                to: number;
                value: any;
              }>;
              needs: number;
              pin?: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
              value?: any;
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
      attached: FunctionReference<
        "query",
        "internal",
        { fields: Array<string> },
        Array<{ rowId: string; table: string }>,
        Name
      >;
      begin: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: string | null;
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          identity?: string;
          pins: Array<{
            capability?: { cap: string; seq: number };
            field: string;
            seq?: number;
          }>;
          writer: ArrayBuffer;
        },
        Array<null | {
          code: "EMBEDDED_INVALID_ARGUMENT";
          refusal:
            "capabilityMissing" | "capabilityForeign" | "capabilityStale";
        }>,
        Name
      >;
      bound: FunctionReference<
        "query",
        "internal",
        {
          join: string;
          rows: Array<{
            fields: Array<{ field: string; kind?: any; optional?: boolean }>;
            rowId: string;
            table: string;
          }>;
        },
        Array<string>,
        Name
      >;
      close: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: string | null;
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          holds: Array<{ cap?: string; hold: string }>;
          identity?: string;
        },
        Array<null | { refused: { data: any; message: string } }>,
        Name
      >;
      detach: FunctionReference<
        "mutation",
        "internal",
        {
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          rows: Array<{
            fields: Array<string>;
            rowId: string;
            search?: Array<{ field: string; id: string; table: string }>;
            table: string;
          }>;
        },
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
          epoch: string | null;
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          identity?: string;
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
          released: number;
          root: string;
          stood: Array<{ field: string; needs: number }>;
          wake: boolean;
          writer: ArrayBuffer;
          writes: Array<{
            base?: {
              base: number;
              fixes?: ArrayBuffer;
              folded?: number;
              frame?: ArrayBuffer;
              head?: {
                _creationTime: number;
                _id: string;
                carried?: ArrayBuffer;
                count: number;
                dropped: number;
                droppedAt?: number;
                field: string;
                kind?: any;
                last?: { seq: number; writer: string };
                lineage?: string;
                lists?: ArrayBuffer;
                mark?: ArrayBuffer;
                name?: string;
                pages?: number;
                prior: number;
                rendered?: {
                  counts?: Array<number>;
                  json?: boolean;
                  next?: number;
                  parts?: Array<number>;
                  shapes?: Array<number>;
                  text?: string;
                };
                root?: ArrayBuffer;
                roots?: ArrayBuffer;
                rowId?: string;
                search?: { field: string; id: string; table: string };
                seq: number;
                shown?: { bytes: number; rows: number };
                stored?: { bytes: number; rows: number };
                swept?: number;
                table?: string;
                tops?: ArrayBuffer;
              };
              json?: string;
              marks?: Array<{
                from: number;
                key: string;
                to: number;
                value: any;
              }>;
              needs: number;
              pin?: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
              value?: any;
            };
            field: string;
            kind?: any;
            lineage: string;
            place: { field: string; rowId: string; table: string };
            search?: { field: string; id: string; table: string };
            unnamed?: Array<{ id: string; path: string; table: string }>;
            windows?: Array<{ at: number; cut: number; path: Array<string> }>;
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
          follow?: Array<{ cap: string; field: string; seq: number }>;
          handle?: string;
          heads?: Array<{ field: string; seq: number }>;
          outcome:
            | "merge"
            | "head"
            | "none"
            | "rejected"
            | "limitExceeded"
            | "reclaimed"
            | "acked"
            | "out-of-order"
            | "clock"
            | "unbound";
          queued: boolean;
          readyThrough: number;
          seq: number;
        },
        Name
      >;
      feed: FunctionReference<
        "query",
        "internal",
        {
          fields: Array<{
            after: number;
            cap?: string;
            field: string;
            mark?: ArrayBuffer;
            seq: number;
          }>;
          identity?: string;
          ids: Array<{ field: string; table: string; tables: Array<string> }>;
        },
        Array<
          | null
          | "diverged"
          | {
              capability: { cap: string; seq: number };
              entries: Array<ArrayBuffer>;
              heads: Array<{ own: ArrayBuffer; seq: number }>;
              kept: number;
              mark?: ArrayBuffer;
              named: Array<{ id: string; lineage: string; table: string }>;
              seq: number;
            }
          | { refused: { data: any; message: string } }
        >,
        Name
      >;
      fold: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: string | null;
          records: Array<{ counter: number; since: number }>;
          writer: ArrayBuffer;
        },
        null,
        Name
      >;
      hosted: FunctionReference<
        "query",
        "internal",
        {
          rows: Array<{
            fields: Array<{ field: string; kind?: any; optional?: boolean }>;
            rowId: string;
            table: string;
          }>;
        },
        Array<{
          fields: Array<{
            base: {
              base: number;
              fixes?: ArrayBuffer;
              folded?: number;
              frame?: ArrayBuffer;
              head?: {
                _creationTime: number;
                _id: string;
                carried?: ArrayBuffer;
                count: number;
                dropped: number;
                droppedAt?: number;
                field: string;
                kind?: any;
                last?: { seq: number; writer: string };
                lineage?: string;
                lists?: ArrayBuffer;
                mark?: ArrayBuffer;
                name?: string;
                pages?: number;
                prior: number;
                rendered?: {
                  counts?: Array<number>;
                  json?: boolean;
                  next?: number;
                  parts?: Array<number>;
                  shapes?: Array<number>;
                  text?: string;
                };
                root?: ArrayBuffer;
                roots?: ArrayBuffer;
                rowId?: string;
                search?: { field: string; id: string; table: string };
                seq: number;
                shown?: { bytes: number; rows: number };
                stored?: { bytes: number; rows: number };
                swept?: number;
                table?: string;
                tops?: ArrayBuffer;
              };
              json?: string;
              marks?: Array<{
                from: number;
                key: string;
                to: number;
                value: any;
              }>;
              needs: number;
              pin?: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
              value?: any;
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
      kept: FunctionReference<
        "query",
        "internal",
        { field: string },
        Array<string>,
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
          epoch: string | null;
          fields: Array<{
            cap?: string;
            field: string;
            pending: Array<{ high: number; low: number }>;
            pin?: true;
            seq: number;
          }>;
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          identity?: string;
          ids: Array<{ field: string; table: string; tables: Array<string> }>;
          writer: ArrayBuffer;
        },
        Array<
          | {
              capability: { cap: string; seq: number };
              held: Array<{ high: number; low: number }>;
              hold?: string;
              mark?: ArrayBuffer;
              named: Array<{ id: string; lineage: string; table: string }>;
              page: {
                done: boolean;
                next: ArrayBuffer;
                pages: Array<ArrayBuffer>;
              };
              pinned?: number;
              root: ArrayBuffer;
              seq: number;
              tops: ArrayBuffer;
            }
          | { refused: { data: any; message: string } }
        >,
        Name
      >;
      placed: FunctionReference<
        "query",
        "internal",
        { counter: number; field: string; replicaId: string },
        null | { heads: Array<ArrayBuffer> } | "swept",
        Name
      >;
      prepare: FunctionReference<
        "query",
        "internal",
        {
          identity?: string;
          records: Array<{
            bases: Array<{
              base: number;
              cap?: { cap: string; seq: number };
              ref: string;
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
            rows: Array<{
              fields: Array<{ field: string; kind?: any; optional?: boolean }>;
              rowId: string;
              table: string;
            }>;
          }>;
          root: string;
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
            follow?: Array<{ cap: string; field: string; seq: number }>;
            handle?: string;
            heads?: Array<{ field: string; seq: number }>;
            outcome:
              | "merge"
              | "head"
              | "none"
              | "rejected"
              | "limitExceeded"
              | "reclaimed"
              | "acked"
              | "out-of-order"
              | "clock"
              | "unbound";
            readyThrough: number;
            seq: number;
          }>;
          pages: Array<Array<number>>;
          reads: Array<
            Array<{
              fields: Array<{
                base: {
                  base: number;
                  chain?: {
                    at: number;
                    edits?: Array<
                      | { path: Array<number>; value: string }
                      | {
                          from: number;
                          members: Array<string>;
                          path: Array<number>;
                          to: number;
                        }
                    >;
                    json?: string;
                  };
                  fixes?: ArrayBuffer;
                  folded?: number;
                  frame?: ArrayBuffer;
                  head?: {
                    _creationTime: number;
                    _id: string;
                    carried?: ArrayBuffer;
                    count: number;
                    dropped: number;
                    droppedAt?: number;
                    field: string;
                    kind?: any;
                    last?: { seq: number; writer: string };
                    lineage?: string;
                    lists?: ArrayBuffer;
                    mark?: ArrayBuffer;
                    name?: string;
                    pages?: number;
                    prior: number;
                    rendered?: {
                      counts?: Array<number>;
                      json?: boolean;
                      next?: number;
                      parts?: Array<number>;
                      shapes?: Array<number>;
                      text?: string;
                    };
                    root?: ArrayBuffer;
                    roots?: ArrayBuffer;
                    rowId?: string;
                    search?: { field: string; id: string; table: string };
                    seq: number;
                    shown?: { bytes: number; rows: number };
                    stored?: { bytes: number; rows: number };
                    swept?: number;
                    table?: string;
                    tops?: ArrayBuffer;
                  };
                  json?: string;
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  needs: number;
                  pin?: number;
                  state?: ArrayBuffer;
                  text?: string;
                  token: string;
                  value?: any;
                };
                field: string;
                ref: string;
              }>;
              lineage: string;
              rowId: string;
              table: string;
            }>
          >;
          refused: Array<{
            at: number;
            error: {
              code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
              data?: any;
              reason?: string;
              refusal?: "limitExceeded";
            };
          }>;
        },
        Name
      >;
      read: FunctionReference<
        "query",
        "internal",
        {
          identity?: string;
          reads: Array<{ after: ArrayBuffer; cap?: string; hold: string }>;
        },
        Array<
          | { done: boolean; next: ArrayBuffer; pages: Array<ArrayBuffer> }
          | { refused: { data: any; message: string } }
        >,
        Name
      >;
      searched: FunctionReference<
        "query",
        "internal",
        { field: string; rowId: string; table: string },
        { duties: number; versions: Array<string> },
        Name
      >;
      selected: FunctionReference<
        "query",
        "internal",
        {
          hits: Array<{
            field: string;
            rowId: string;
            table: string;
            ts: bigint;
          }>;
        },
        { selected: Array<boolean>; snap: bigint },
        Name
      >;
      standing: FunctionReference<
        "query",
        "internal",
        {
          named: Array<string>;
          rows: Array<{
            fields: Array<{ field: string; kind?: any; optional?: boolean }>;
            rowId: string;
            table: string;
          }>;
        },
        Array<{ ref: string; seq: number }>,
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
          pin: null | number;
          placed: null | number;
          root: ArrayBuffer;
          seq: number;
        },
        Name
      >;
      unpin: FunctionReference<
        "mutation",
        "internal",
        {
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          replicaId: string;
        },
        null,
        Name
      >;
      version: FunctionReference<
        "mutation",
        "internal",
        {
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          rows: Array<{ fields: Array<string>; rowId: string; table: string }>;
        },
        null,
        Name
      >;
      write: FunctionReference<
        "mutation",
        "internal",
        {
          handles?: {
            retire: import("convex/server").FunctionHandle_future<
              "mutation",
              { table: string; versions: Array<string> },
              null
            >;
            version: import("convex/server").FunctionHandle_future<
              "mutation",
              {
                drop?: string;
                field: string;
                id: string;
                replace?: string;
                table: string;
                text: string;
              },
              string | null
            >;
          };
          writes: Array<{
            base?: {
              base: number;
              fixes?: ArrayBuffer;
              folded?: number;
              frame?: ArrayBuffer;
              head?: {
                _creationTime: number;
                _id: string;
                carried?: ArrayBuffer;
                count: number;
                dropped: number;
                droppedAt?: number;
                field: string;
                kind?: any;
                last?: { seq: number; writer: string };
                lineage?: string;
                lists?: ArrayBuffer;
                mark?: ArrayBuffer;
                name?: string;
                pages?: number;
                prior: number;
                rendered?: {
                  counts?: Array<number>;
                  json?: boolean;
                  next?: number;
                  parts?: Array<number>;
                  shapes?: Array<number>;
                  text?: string;
                };
                root?: ArrayBuffer;
                roots?: ArrayBuffer;
                rowId?: string;
                search?: { field: string; id: string; table: string };
                seq: number;
                shown?: { bytes: number; rows: number };
                stored?: { bytes: number; rows: number };
                swept?: number;
                table?: string;
                tops?: ArrayBuffer;
              };
              json?: string;
              marks?: Array<{
                from: number;
                key: string;
                to: number;
                value: any;
              }>;
              needs: number;
              pin?: number;
              state?: ArrayBuffer;
              text?: string;
              token: string;
              value?: any;
            };
            field: string;
            kind?: any;
            lineage: string;
            place: { field: string; rowId: string; table: string };
            search?: { field: string; id: string; table: string };
            unnamed?: Array<{ id: string; path: string; table: string }>;
            written: any;
          }>;
        },
        null,
        Name
      >;
    };
  };
