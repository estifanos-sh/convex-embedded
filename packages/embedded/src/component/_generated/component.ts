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
        "current" | "resetting" | "stalled" | "stale" | "unsealed",
        Name
      >;
      reset: FunctionReference<"mutation", "internal", {}, null, Name>;
    };
    fields: {
      adopt: FunctionReference<
        "mutation",
        "internal",
        {
          digest: string;
          field: string;
          kind: any;
          owner: { name: string; rowId: string; table: string };
          tail?: {
            absorbed?: Array<{
              after: ArrayBuffer;
              body: string;
              origins: Array<{
                first: string;
                left?: string;
                right?: string;
                seq: number;
                ts: bigint;
              }>;
              slot: string;
              through: ArrayBuffer;
              units: Array<{
                index: number;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
            }>;
            covered: ArrayBuffer;
            digest?: string;
            fixed: ArrayBuffer;
            ids?: Array<{ id: string; key?: string }>;
            lists?: Array<{
              rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
              slot: string;
            }>;
            opened?: true;
            rows: Array<{
              refused?: true;
              row: ArrayBuffer;
              seq: number;
              ts: bigint;
            }>;
            shown: ArrayBuffer;
          };
          value?: any;
          view?: { after: ArrayBuffer; row?: ArrayBuffer };
        },
        {
          tail: {
            absorbed?: Array<{
              after: ArrayBuffer;
              body: string;
              origins: Array<{
                first: string;
                left?: string;
                right?: string;
                seq: number;
                ts: bigint;
              }>;
              slot: string;
              through: ArrayBuffer;
              units: Array<{
                index: number;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
            }>;
            covered: ArrayBuffer;
            digest?: string;
            fixed: ArrayBuffer;
            ids?: Array<{ id: string; key?: string }>;
            lists?: Array<{
              rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
              slot: string;
            }>;
            opened?: true;
            rows: Array<{
              refused?: true;
              row: ArrayBuffer;
              seq: number;
              ts: bigint;
            }>;
            shown: ArrayBuffer;
          };
          view?: {
            below: boolean;
            cuts: Array<
              | {
                  after: string;
                  before: string;
                  kind: "text";
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  offset: number;
                  path: Array<string>;
                  removed: number;
                  rich: boolean;
                }
              | { key: string; kind: "key"; path: Array<string>; value?: any }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string>; value?: any }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string>;
                  present: boolean;
                }
            >;
            digest?: string;
            full: boolean;
            lagged: boolean;
            read?: {
              bytesRead: number;
              databaseQueries: number;
              documentsRead: number;
            };
            rendered?: Array<
              | {
                  after: string;
                  before: string;
                  kind: "text";
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  offset: number;
                  path: Array<string>;
                  removed: number;
                  rich: boolean;
                }
              | { key: string; kind: "key"; path: Array<string>; value?: any }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string>; value?: any }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string>;
                  present: boolean;
                }
            >;
            started: boolean;
            tail: {
              absorbed?: Array<{
                after: ArrayBuffer;
                body: string;
                origins: Array<{
                  first: string;
                  left?: string;
                  right?: string;
                  seq: number;
                  ts: bigint;
                }>;
                slot: string;
                through: ArrayBuffer;
                units: Array<{
                  index: number;
                  row: ArrayBuffer;
                  seq: number;
                  ts: bigint;
                }>;
              }>;
              covered: ArrayBuffer;
              digest?: string;
              fixed: ArrayBuffer;
              ids?: Array<{ id: string; key?: string }>;
              lists?: Array<{
                rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
                slot: string;
              }>;
              opened?: true;
              rows: Array<{
                refused?: true;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
              shown: ArrayBuffer;
            };
            through?: Array<
              | {
                  after: string;
                  before: string;
                  kind: "text";
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  offset: number;
                  path: Array<string>;
                  removed: number;
                  rich: boolean;
                }
              | { key: string; kind: "key"; path: Array<string>; value?: any }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string>; value?: any }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string>;
                  present: boolean;
                }
            >;
            unstated: boolean;
          };
        },
        Name
      >;
      born: FunctionReference<
        "mutation",
        "internal",
        { fields: Array<{ field: string; kind: any }> },
        Array<string>,
        Name
      >;
      check: FunctionReference<
        "query",
        "internal",
        {
          identity?: string;
          writes: Array<{ cap?: string; field: string; upTo?: bigint }>;
        },
        null,
        Name
      >;
      collect: FunctionReference<
        "mutation",
        "internal",
        { fields: Array<string>; rowId: string; table: string },
        null,
        Name
      >;
      compile: FunctionReference<
        "query",
        "internal",
        {
          writes: Array<{
            digest: string;
            field: string;
            head?: any;
            headDigest?: string;
            kind: any;
            written?: any;
          }>;
        },
        Array<{
          adopted?: { digest: string; row?: ArrayBuffer };
          cuts: Array<
            | {
                after: string;
                before: string;
                kind: "text";
                marks?: Array<{
                  from: number;
                  key: string;
                  to: number;
                  value: any;
                }>;
                offset: number;
                path: Array<string>;
                removed: number;
                rich: boolean;
              }
            | { key: string; kind: "key"; path: Array<string>; value?: any }
            | {
                kind: "member";
                member: any;
                path: Array<string>;
                present: boolean;
              }
            | { kind: "value"; path: Array<string>; value?: any }
            | {
                field: any;
                kind: "presence";
                path: Array<string>;
                present: boolean;
              }
          >;
          field: string;
          written?: { digest: string; row?: ArrayBuffer };
        }>,
        Name
      >;
      control: FunctionReference<
        "query",
        "internal",
        { field: string },
        null | {
          failure?: string;
          job?: string;
          owner: { name: string; rowId: string; table: string };
          term: number;
        },
        Name
      >;
      digest: FunctionReference<
        "query",
        "internal",
        { field: string },
        string | null,
        Name
      >;
      feed: FunctionReference<
        "query",
        "internal",
        {
          fields: Array<{
            cap?: string;
            cursor: { seq: number; ts: bigint } | null;
            field: string;
            own?: string;
            upTo?: bigint;
          }>;
          identity?: string;
        },
        Array<{
          cursor: { seq: number; ts: bigint } | null;
          diverged?: true;
          more: boolean;
          named: Array<{ id: string; lineage: string; table: string }>;
          rows: Array<{ refused?: true; row: ArrayBuffer }>;
          shown?: number;
        }>,
        Name
      >;
      flip: FunctionReference<
        "mutation",
        "internal",
        { field: string; kind: any; term: number },
        boolean,
        Name
      >;
      fold: FunctionReference<
        "mutation",
        "internal",
        {
          field: string;
          kind: any;
          limit?: number;
          seen: string;
          tail?: {
            absorbed?: Array<{
              after: ArrayBuffer;
              body: string;
              origins: Array<{
                first: string;
                left?: string;
                right?: string;
                seq: number;
                ts: bigint;
              }>;
              slot: string;
              through: ArrayBuffer;
              units: Array<{
                index: number;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
            }>;
            covered: ArrayBuffer;
            digest?: string;
            fixed: ArrayBuffer;
            ids?: Array<{ id: string; key?: string }>;
            lists?: Array<{
              rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
              slot: string;
            }>;
            opened?: true;
            rows: Array<{
              refused?: true;
              row: ArrayBuffer;
              seq: number;
              ts: bigint;
            }>;
            shown: ArrayBuffer;
          };
        },
        {
          cuts: Array<
            | {
                after: string;
                before: string;
                kind: "text";
                marks?: Array<{
                  from: number;
                  key: string;
                  to: number;
                  value: any;
                }>;
                offset: number;
                path: Array<string>;
                removed: number;
                rich: boolean;
              }
            | { key: string; kind: "key"; path: Array<string>; value?: any }
            | {
                kind: "member";
                member: any;
                path: Array<string>;
                present: boolean;
              }
            | { kind: "value"; path: Array<string>; value?: any }
            | {
                field: any;
                kind: "presence";
                path: Array<string>;
                present: boolean;
              }
          >;
          more: boolean;
          moved?: true;
          shows?: true;
          term: number;
        },
        Name
      >;
      hand: FunctionReference<
        "mutation",
        "internal",
        { digest?: string; field: string; job: string; term: number },
        null,
        Name
      >;
      hosted: FunctionReference<
        "mutation",
        "internal",
        {
          bump: Array<{ rowId: string; table: string }>;
          writes: Array<{
            adopted?: { digest: string; row?: ArrayBuffer };
            field: string;
            written?: { digest: string; row?: ArrayBuffer };
          }>;
        },
        null | Array<{ field: string; log: string }>,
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
      pairs: FunctionReference<
        "query",
        "internal",
        { entered: boolean; field: string; kind: any },
        {
          named: Array<{ id: string; lineage: string; table: string }>;
          read?: {
            bytesRead: number;
            databaseQueries: number;
            documentsRead: number;
          };
        },
        Name
      >;
      push: FunctionReference<
        "mutation",
        "internal",
        {
          acked: number;
          bump: Array<{ rowId: string; table: string }>;
          clock: number;
          effects?: {
            inserts: Array<{ id: string; ordinal: number; table: string }>;
            revisions: Array<{ ordinal: number; revId: string }>;
            schedules: Array<{ id: string; ordinal: number }>;
            uploads: Array<{ ordinal: number; url: string }>;
          };
          envelope: {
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
          epoch: string | null;
          fence: Array<{ rowId: string; table: string }>;
          fields: Array<{
            at?: number;
            cap?: string;
            compile?: { digest?: string; head?: any; written?: any };
            digest?: string;
            field: string;
            kind: any;
            owner: { name: string; rowId: string; table: string };
            refused?: true;
            rendered?: Array<
              | {
                  after: string;
                  before: string;
                  kind: "text";
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  offset: number;
                  path: Array<string>;
                  removed: number;
                  rich: boolean;
                }
              | { key: string; kind: "key"; path: Array<string>; value?: any }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string>; value?: any }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string>;
                  present: boolean;
                }
            >;
            started: boolean;
            upTo?: bigint;
          }>;
          identity?: string;
          inserted: Array<{
            id: string;
            lineage: string;
            ordinal: number;
            table: string;
          }>;
          minted: number;
          outcome: "merge" | "head" | "none" | "rejected" | "limitExceeded";
          rendering: boolean;
          root: string;
          rows: Array<ArrayBuffer>;
          seq: number;
          tails: Array<{
            field: string;
            tail: {
              absorbed?: Array<{
                after: ArrayBuffer;
                body: string;
                origins: Array<{
                  first: string;
                  left?: string;
                  right?: string;
                  seq: number;
                  ts: bigint;
                }>;
                slot: string;
                through: ArrayBuffer;
                units: Array<{
                  index: number;
                  row: ArrayBuffer;
                  seq: number;
                  ts: bigint;
                }>;
              }>;
              covered: ArrayBuffer;
              digest?: string;
              fixed: ArrayBuffer;
              ids?: Array<{ id: string; key?: string }>;
              lists?: Array<{
                rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
                slot: string;
              }>;
              opened?: true;
              rows: Array<{
                refused?: true;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
              shown: ArrayBuffer;
            };
          }>;
          writer: ArrayBuffer;
        },
        {
          born: Array<string>;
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
          fields?: Array<{
            carried?: Array<ArrayBuffer>;
            field: string;
            row?: ArrayBuffer;
            spent?: Array<{ counter: number; writer: ArrayBuffer }>;
          }>;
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
            | "clock"
            | "unbound";
          readyThrough: number;
          rendered: Array<{
            cuts: Array<
              | {
                  after: string;
                  before: string;
                  kind: "text";
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  offset: number;
                  path: Array<string>;
                  removed: number;
                  rich: boolean;
                }
              | { key: string; kind: "key"; path: Array<string>; value?: any }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string>; value?: any }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string>;
                  present: boolean;
                }
            >;
            field: string;
            log: string;
            passed: boolean;
          }>;
          stamp?: number;
          tails: Array<{
            field: string;
            tail: {
              absorbed?: Array<{
                after: ArrayBuffer;
                body: string;
                origins: Array<{
                  first: string;
                  left?: string;
                  right?: string;
                  seq: number;
                  ts: bigint;
                }>;
                slot: string;
                through: ArrayBuffer;
                units: Array<{
                  index: number;
                  row: ArrayBuffer;
                  seq: number;
                  ts: bigint;
                }>;
              }>;
              covered: ArrayBuffer;
              digest?: string;
              fixed: ArrayBuffer;
              ids?: Array<{ id: string; key?: string }>;
              lists?: Array<{
                rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
                slot: string;
              }>;
              opened?: true;
              rows: Array<{
                refused?: true;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
              shown: ArrayBuffer;
            };
          }>;
          unlogged: Array<string>;
        },
        Name
      >;
      rendered: FunctionReference<
        "mutation",
        "internal",
        { writes: Array<{ digest: string; log: string; raises: boolean }> },
        null,
        Name
      >;
      seed: FunctionReference<
        "mutation",
        "internal",
        {
          identity?: string;
          writes: Array<{
            cap?: string;
            field: string;
            named: string;
            owner: { name: string; rowId: string; table: string };
            proof?: { digest: string; kind: any; value?: any };
            upTo?: bigint;
          }>;
        },
        Array<{ cap: string; field: string; seeded: boolean; upTo: bigint }>,
        Name
      >;
      view: FunctionReference<
        "query",
        "internal",
        {
          after: ArrayBuffer;
          entered: boolean;
          field: string;
          kind: any;
          render?: true;
          row?: ArrayBuffer;
          tail?: {
            absorbed?: Array<{
              after: ArrayBuffer;
              body: string;
              origins: Array<{
                first: string;
                left?: string;
                right?: string;
                seq: number;
                ts: bigint;
              }>;
              slot: string;
              through: ArrayBuffer;
              units: Array<{
                index: number;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
            }>;
            covered: ArrayBuffer;
            digest?: string;
            fixed: ArrayBuffer;
            ids?: Array<{ id: string; key?: string }>;
            lists?: Array<{
              rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
              slot: string;
            }>;
            opened?: true;
            rows: Array<{
              refused?: true;
              row: ArrayBuffer;
              seq: number;
              ts: bigint;
            }>;
            shown: ArrayBuffer;
          };
        },
        {
          below: boolean;
          cuts: Array<
            | {
                after: string;
                before: string;
                kind: "text";
                marks?: Array<{
                  from: number;
                  key: string;
                  to: number;
                  value: any;
                }>;
                offset: number;
                path: Array<string>;
                removed: number;
                rich: boolean;
              }
            | { key: string; kind: "key"; path: Array<string>; value?: any }
            | {
                kind: "member";
                member: any;
                path: Array<string>;
                present: boolean;
              }
            | { kind: "value"; path: Array<string>; value?: any }
            | {
                field: any;
                kind: "presence";
                path: Array<string>;
                present: boolean;
              }
          >;
          digest?: string;
          full: boolean;
          lagged: boolean;
          read?: {
            bytesRead: number;
            databaseQueries: number;
            documentsRead: number;
          };
          rendered?: Array<
            | {
                after: string;
                before: string;
                kind: "text";
                marks?: Array<{
                  from: number;
                  key: string;
                  to: number;
                  value: any;
                }>;
                offset: number;
                path: Array<string>;
                removed: number;
                rich: boolean;
              }
            | { key: string; kind: "key"; path: Array<string>; value?: any }
            | {
                kind: "member";
                member: any;
                path: Array<string>;
                present: boolean;
              }
            | { kind: "value"; path: Array<string>; value?: any }
            | {
                field: any;
                kind: "presence";
                path: Array<string>;
                present: boolean;
              }
          >;
          started: boolean;
          tail: {
            absorbed?: Array<{
              after: ArrayBuffer;
              body: string;
              origins: Array<{
                first: string;
                left?: string;
                right?: string;
                seq: number;
                ts: bigint;
              }>;
              slot: string;
              through: ArrayBuffer;
              units: Array<{
                index: number;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
            }>;
            covered: ArrayBuffer;
            digest?: string;
            fixed: ArrayBuffer;
            ids?: Array<{ id: string; key?: string }>;
            lists?: Array<{
              rows: Array<{ row: ArrayBuffer; seq: number; ts: bigint }>;
              slot: string;
            }>;
            opened?: true;
            rows: Array<{
              refused?: true;
              row: ArrayBuffer;
              seq: number;
              ts: bigint;
            }>;
            shown: ArrayBuffer;
          };
          through?: Array<
            | {
                after: string;
                before: string;
                kind: "text";
                marks?: Array<{
                  from: number;
                  key: string;
                  to: number;
                  value: any;
                }>;
                offset: number;
                path: Array<string>;
                removed: number;
                rich: boolean;
              }
            | { key: string; kind: "key"; path: Array<string>; value?: any }
            | {
                kind: "member";
                member: any;
                path: Array<string>;
                present: boolean;
              }
            | { kind: "value"; path: Array<string>; value?: any }
            | {
                field: any;
                kind: "presence";
                path: Array<string>;
                present: boolean;
              }
          >;
          unstated: boolean;
        },
        Name
      >;
      wedge: FunctionReference<
        "mutation",
        "internal",
        { field: string; message: string },
        null,
        Name
      >;
    };
    protocol: {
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
              field: string;
              order: number;
              rowId: string;
              table: string;
              value: any;
            }>;
          };
          id?: string;
          replayed: boolean;
        },
        string,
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
        {
          id: string;
          rows: Array<{
            held: Array<{ field: string; stamp?: number }>;
            rowId: string;
            table: string;
          }>;
        },
        Array<{
          field: string;
          id: string;
          order: number;
          rowId: string;
          stamp: number;
          table: string;
          value?: any;
        }>,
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
          clock: number;
          envelope: {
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
          epoch: string | null;
          error: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
          identity?: string;
          minted: number;
          root: string;
          rows: Array<ArrayBuffer>;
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
          fields?: Array<{
            carried?: Array<ArrayBuffer>;
            field: string;
            row?: ArrayBuffer;
            spent?: Array<{ counter: number; writer: ArrayBuffer }>;
          }>;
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
            | "clock"
            | "unbound";
          readyThrough: number;
          stamp?: number;
        },
        Name
      >;
      through: FunctionReference<
        "query",
        "internal",
        { writer: ArrayBuffer },
        number,
        Name
      >;
    };
    replays: {
      hand: FunctionReference<
        "mutation",
        "internal",
        {
          checkpoints: Array<
            | {
                insert?: number;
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
          id: string;
          views: Array<{
            name: string;
            rowId: string;
            table: string;
            viewed: {
              below: boolean;
              cuts: Array<
                | {
                    after: string;
                    before: string;
                    kind: "text";
                    marks?: Array<{
                      from: number;
                      key: string;
                      to: number;
                      value: any;
                    }>;
                    offset: number;
                    path: Array<string>;
                    removed: number;
                    rich: boolean;
                  }
                | { key: string; kind: "key"; path: Array<string>; value?: any }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string>; value?: any }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string>;
                    present: boolean;
                  }
              >;
              field: string;
              started: boolean;
              through?: Array<
                | {
                    after: string;
                    before: string;
                    kind: "text";
                    marks?: Array<{
                      from: number;
                      key: string;
                      to: number;
                      value: any;
                    }>;
                    offset: number;
                    path: Array<string>;
                    removed: number;
                    rich: boolean;
                  }
                | { key: string; kind: "key"; path: Array<string>; value?: any }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string>; value?: any }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string>;
                    present: boolean;
                  }
              >;
            };
          }>;
        },
        null,
        Name
      >;
      take: FunctionReference<
        "mutation",
        "internal",
        { id: string; key: string; place?: string },
        | {
            insert?: number;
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
        | null,
        Name
      >;
      views: FunctionReference<
        "query",
        "internal",
        { id: string; rowId: string; table: string },
        Array<{
          name: string;
          rowId: string;
          table: string;
          viewed: {
            below: boolean;
            cuts: Array<
              | {
                  after: string;
                  before: string;
                  kind: "text";
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  offset: number;
                  path: Array<string>;
                  removed: number;
                  rich: boolean;
                }
              | { key: string; kind: "key"; path: Array<string>; value?: any }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string>; value?: any }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string>;
                  present: boolean;
                }
            >;
            field: string;
            started: boolean;
            through?: Array<
              | {
                  after: string;
                  before: string;
                  kind: "text";
                  marks?: Array<{
                    from: number;
                    key: string;
                    to: number;
                    value: any;
                  }>;
                  offset: number;
                  path: Array<string>;
                  removed: number;
                  rich: boolean;
                }
              | { key: string; kind: "key"; path: Array<string>; value?: any }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string>; value?: any }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string>;
                  present: boolean;
                }
            >;
          };
        }>,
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
      page: FunctionReference<
        "query",
        "internal",
        {},
        { caps: ArrayBuffer; key: ArrayBuffer; mac: ArrayBuffer },
        Name
      >;
      span: FunctionReference<
        "query",
        "internal",
        {},
        { caps: ArrayBuffer; key: ArrayBuffer; mac: ArrayBuffer },
        Name
      >;
    };
  };
