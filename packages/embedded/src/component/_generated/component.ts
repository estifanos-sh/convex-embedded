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
    chunks: {
      admitted: FunctionReference<
        "query",
        "internal",
        { writer: string },
        null | number,
        Name
      >;
      backlog: FunctionReference<
        "query",
        "internal",
        { rowId: string; table: string },
        { rows: number; seq: number; ts: bigint },
        Name
      >;
      bodies: FunctionReference<
        "query",
        "internal",
        {
          field: string;
          incs: Array<number>;
          version: { counter: number; nonce: string };
        },
        null | Array<any>,
        Name
      >;
      check: FunctionReference<
        "query",
        "internal",
        {
          digest: string;
          field: string;
          kind: any;
          ops: Array<ArrayBuffer>;
          whole?: boolean;
          writer: string;
        },
        {
          admissions: Array<any>;
          asked: Array<string>;
          behind?: true;
          bodies: Array<any>;
          counters?: Array<any>;
          heads: Array<any>;
          kept?: true;
          maps: Array<any>;
          markers: Array<any>;
          names: Array<any>;
          rows: Array<any>;
          snapshot: bigint;
        },
        Name
      >;
      fold: FunctionReference<
        "mutation",
        "internal",
        {
          cut?: { seq: number; ts: bigint };
          entry?: { counter: number; nonce: string };
          field: string;
          kind: any;
          name: string;
          own?: Array<{
            pair?: {
              control?: { counter: number; nonce: string };
              row?: { counter: number; nonce: string };
              seed?: string;
            };
            principal?: string;
            records: ArrayBuffer;
            seed?: string;
            writer: string;
          }>;
          refused?: string;
          rest: number;
          room?: string;
          rowId: string;
          table: string;
          value?: any;
        },
        | { kind: "idle" }
        | {
            entered: boolean;
            flipped: number;
            kind: "folded";
            more: boolean;
            records: number;
            shown: boolean;
            value: any;
            version: { counter: number; nonce: string };
          }
        | { flipped: number; kind: "collected"; more: boolean },
        Name
      >;
      follow: FunctionReference<
        "query",
        "internal",
        {
          fields: Array<{
            cap?: string;
            entry?: { counter: number; nonce: string };
            field: string;
            kind: any;
            upTo?: bigint;
            value: any;
            version?: { counter: number; nonce: string };
          }>;
          identity?: string;
          writer?: string;
        },
        Array<
          | { kind: "unstarted" }
          | {
              adopted: boolean;
              chunks: Array<{ chunk: ArrayBuffer; inc: number }>;
              control: { counter: number; nonce: string };
              directory?: ArrayBuffer;
              kind: "started";
              maps: Array<ArrayBuffer>;
              members?: Array<{
                index?: number;
                next?: {
                  from: number;
                  index?: number;
                  ready?: number;
                  status: null | { counter: number; through?: number };
                  writer: string;
                };
                ready?: number;
                sealed?: true;
                status: null | { counter: number; through?: number };
                writer: string;
              }>;
              nested: Array<{
                address: Array<string>;
                directory?: ArrayBuffer;
                router: ArrayBuffer;
              }>;
              own?: number;
              raw?: any;
              router: ArrayBuffer;
              row: {
                digest: string;
                version?: { counter: number; nonce: string };
              };
              seed: string;
              seeded?: { counter: number; nonce: string };
              status: null | { counter: number; through?: number };
            }
          | {
              control: { counter: number; nonce: string };
              folds: Array<{
                counter: number;
                next: number;
                nonce: string;
                records: ArrayBuffer;
              }>;
              kind: "followed";
              members?: Array<{
                index?: number;
                next?: {
                  from: number;
                  index?: number;
                  ready?: number;
                  status: null | { counter: number; through?: number };
                  writer: string;
                };
                ready?: number;
                sealed?: true;
                status: null | { counter: number; through?: number };
                writer: string;
              }>;
              own?: number;
              row: {
                digest: string;
                version?: { counter: number; nonce: string };
              };
              seed: string;
              seeded?: { counter: number; nonce: string };
              status: null | { counter: number; through?: number };
            }
        >,
        Name
      >;
      hold: FunctionReference<
        "mutation",
        "internal",
        {
          fields: Array<
            Array<{
              cuts?: Array<number>;
              digest?: string;
              entry?: { counter: number; nonce: string };
              field: string;
              framed?: {
                absent?: true;
                base: number;
                row: string;
                stored: number;
              };
              kind: any;
              left?: string;
              logged: number;
              moved?: true;
              name: string;
              named?: {
                index: number;
                version: { counter: number; nonce: string };
                writer: string;
              };
              own?: Array<{
                pair?: {
                  control?: { counter: number; nonce: string };
                  row?: { counter: number; nonce: string };
                  seed?: string;
                };
                principal?: string;
                records: ArrayBuffer;
                seed?: string;
                writer: string;
              }>;
              read?: any;
              rest: number;
              room?: string;
              rowId: string;
              table: string;
              unstarted?: true;
              value?: any;
              viewed?: number;
            }>
          >;
          keep: { bytes: number; documents: number };
          marks: {
            deployed?: number;
            forget: Array<Array<string>>;
            held?: number;
            rows: Array<Array<{ field: string; last: number; rowId: string }>>;
            trusted?: { logged: null | number; stamp: string };
            verdicts: Array<
              Array<{
                bare?: Array<
                  Array<{ digest: string; field: string; own?: number }>
                >;
                counter: number;
                held?: {
                  code?: string;
                  corrections?: Array<
                    Array<{ at: number; correction: ArrayBuffer }>
                  >;
                  each: string;
                  keyed?: Array<
                    Array<{
                      address: Array<string>;
                      at: number;
                      field: string;
                      more?: true;
                      row: ArrayBuffer;
                    }>
                  >;
                };
              }>
            >;
            writer: string;
          };
        },
        Array<
          Array<{
            folded:
              | { kind: "idle" }
              | {
                  entered: boolean;
                  flipped: number;
                  kind: "folded";
                  more: boolean;
                  records: number;
                  shown: boolean;
                  value?: any;
                  version: { counter: number; nonce: string };
                }
              | { flipped: number; kind: "collected"; more: boolean };
            held: boolean;
          }>
        >,
        Name
      >;
      hosted: FunctionReference<
        "mutation",
        "internal",
        {
          entry?: { counter: number; nonce: string };
          field: string;
          handles?: { remint: string; run: string };
          kind: any;
          name: string;
          rest: number;
          rowId: string;
          seen?: number;
          table: string;
          value: any;
          written: any;
        },
        | "unchanged"
        | "reset"
        | {
            folded:
              | { kind: "idle" }
              | {
                  entered: boolean;
                  flipped: number;
                  kind: "folded";
                  more: boolean;
                  records: number;
                  shown: boolean;
                  value?: any;
                  version: { counter: number; nonce: string };
                }
              | { flipped: number; kind: "collected"; more: boolean };
          }
        | { reminting: number },
        Name
      >;
      hostedView: FunctionReference<
        "query",
        "internal",
        { fields: Array<{ field: string; kind: any; value: any }> },
        Array<{ counter: number; value?: any }>,
        Name
      >;
      kept: FunctionReference<
        "query",
        "internal",
        {
          field: string;
          seed?: string;
          version: { counter: number; nonce: string };
        },
        null | Array<ArrayBuffer>,
        Name
      >;
      log: FunctionReference<
        "mutation",
        "internal",
        {
          deployed?: number;
          forget: Array<Array<string>>;
          held?: number;
          marked?: true;
          rows: Array<
            Array<{
              field: string;
              kept?: {
                bytes: number;
                docs: Array<{
                  address: Array<string>;
                  bytes: ArrayBuffer;
                  holding: "chunk" | "ids" | "slots";
                  inc: number;
                }>;
                seed: string;
                version: { counter: number; nonce: string };
              };
              last: number;
              name: string;
              pair?: {
                control?: { counter: number; nonce: string };
                row?: { counter: number; nonce: string };
                seed?: string;
              };
              principal?: string;
              records: ArrayBuffer;
              rowId: string;
              seed?: string;
              seq: number;
              wake: string;
            }>
          >;
          trusted?: { logged: null | number; stamp: string };
          verdicts?: Array<
            Array<{
              bare?: Array<
                Array<{ digest: string; field: string; own?: number }>
              >;
              counter: number;
              held?: {
                code?: string;
                corrections?: Array<
                  Array<{ at: number; correction: ArrayBuffer }>
                >;
                each: string;
                keyed?: Array<
                  Array<{
                    address: Array<string>;
                    at: number;
                    field: string;
                    more?: true;
                    row: ArrayBuffer;
                  }>
                >;
              };
            }>
          >;
          writer: string;
        },
        Array<Array<string>>,
        Name
      >;
      markers: FunctionReference<
        "query",
        "internal",
        { writer: string },
        {
          clock?: number;
          markers: Array<{
            _id: string;
            field: string;
            flipped: Array<{ code: string; counter: number }>;
          }>;
          ready?: number;
          sealed?: true;
        },
        Name
      >;
      passed: FunctionReference<
        "query",
        "internal",
        { rowId: string; seq: number; table: string; ts: bigint },
        "through" | "wedged" | null,
        Name
      >;
      status: FunctionReference<
        "query",
        "internal",
        { field: string; record?: number; writer: string },
        {
          index?: number;
          next?: {
            from: number;
            index?: number;
            ready?: number;
            status: null | { counter: number; through?: number };
            writer: string;
          };
          status: null | { counter: number; through?: number };
        },
        Name
      >;
      tabled: FunctionReference<
        "query",
        "internal",
        { after?: string; limit: number; table: string },
        Array<string>,
        Name
      >;
      tried: FunctionReference<
        "query",
        "internal",
        {
          fields: Array<
            Array<{
              cuts?: Array<number>;
              digest?: string;
              entry?: { counter: number; nonce: string };
              field: string;
              framed?: {
                absent?: true;
                base: number;
                row: string;
                stored: number;
              };
              kind: any;
              left?: string;
              logged: number;
              moved?: true;
              name: string;
              named?: {
                index: number;
                version: { counter: number; nonce: string };
                writer: string;
              };
              own?: Array<{
                pair?: {
                  control?: { counter: number; nonce: string };
                  row?: { counter: number; nonce: string };
                  seed?: string;
                };
                principal?: string;
                records: ArrayBuffer;
                seed?: string;
                writer: string;
              }>;
              read?: any;
              rest: number;
              room?: string;
              rowId: string;
              table: string;
              unstarted?: true;
              value?: any;
              viewed?: number;
            }>
          >;
          keep: { bytes: number; documents: number };
          room: {
            bytesRead: number;
            bytesWritten: number;
            databaseQueries: number;
            documentsRead: number;
            documentsWritten: number;
            fileReadBytes: number;
            fileWriteBytes: number;
            filesRead: number;
            filesWritten: number;
            functionsScheduled: number;
            scheduledFunctionArgsBytes: number;
          };
          through?: number;
        },
        {
          held: boolean;
          refused?: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
        },
        Name
      >;
      unfolded: FunctionReference<
        "query",
        "internal",
        { fields: Array<string> },
        Array<boolean>,
        Name
      >;
    };
    contracts: {
      denied: FunctionReference<
        "query",
        "internal",
        { writers: Array<string> },
        Array<{ code: string; counter: number; field: string; writer: string }>,
        Name
      >;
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
        "current" | "reset" | "stalled" | "stale" | "unsealed",
        Name
      >;
      reminted: FunctionReference<
        "mutation",
        "internal",
        { after: number; id?: string; slice: number; table?: string },
        null,
        Name
      >;
      reminting: FunctionReference<
        "query",
        "internal",
        { slice: number },
        null | { after: number; id?: string; index: number; table: string },
        Name
      >;
      reset: FunctionReference<
        "mutation",
        "internal",
        { handles?: { remint: string; run: string } },
        null,
        Name
      >;
    };
    directory: {
      homes: FunctionReference<
        "query",
        "internal",
        { keys: Array<string>; principal: string; root: string },
        Array<{ key: string; relay?: string }>,
        Name
      >;
      listed: FunctionReference<
        "query",
        "internal",
        { key: string },
        boolean,
        Name
      >;
      published: FunctionReference<
        "query",
        "internal",
        { name: string; principal: string },
        { public: ArrayBuffer } | null,
        Name
      >;
      read: FunctionReference<
        "query",
        "internal",
        { principal: string },
        Array<{ index: bigint; key: string; relay?: string }>,
        Name
      >;
      write: FunctionReference<
        "mutation",
        "internal",
        {
          key: string;
          principal: string;
          published: ArrayBuffer;
          relay?: string;
          replica: string;
          user: string;
        },
        null,
        Name
      >;
    };
    fields: {
      admit: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: string | null;
          identity?: string;
          records: Array<{ counter: number; seed: string }>;
          replicaId: string;
          root: string;
        },
        {
          admission: null | {
            _id: string;
            acked?: number;
            clock: number;
            identity?: string;
            readyThrough: number;
            root?: string;
            sealed?: true;
            writer: string;
          };
          answers: Array<{
            bare?: Array<
              Array<{ digest: string; field: string; own?: number }>
            >;
            clock?: number;
            effects?: {
              inserts?: string;
              revisions?: Array<{ ordinal: number; revId: string }>;
              schedules?: Array<{ id: string; ordinal: number }>;
              uploads?: Array<{ ordinal: number; url: string }>;
            };
            error?: {
              code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
              data?: any;
              reason?: string;
              refusal?: "limitExceeded";
            };
            fields?: Array<{ field: string }>;
            held?: {
              code?: string;
              corrections?: Array<
                Array<{ at: number; correction: ArrayBuffer }>
              >;
              each: string;
              keyed?: Array<
                Array<{
                  address: Array<string>;
                  at: number;
                  field: string;
                  more?: true;
                  row: ArrayBuffer;
                }>
              >;
            };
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
              | "unbound"
              | "taken"
              | "held";
            readyThrough: number;
            stamp?: number;
            wait?: {
              backlog: number;
              rowId: string;
              seq: number;
              table: string;
              ts: bigint;
            };
          }>;
          bound: boolean;
        },
        Name
      >;
      born: FunctionReference<
        "mutation",
        "internal",
        { fields: Array<{ field: string; kind: any }> },
        null,
        Name
      >;
      collect: FunctionReference<
        "mutation",
        "internal",
        { rows: ArrayBuffer },
        null,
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
      driving: FunctionReference<
        "query",
        "internal",
        {
          logs?: { held: boolean; logged: boolean };
          rowId: string;
          table: string;
        },
        null | {
          bound?: bigint;
          control?: string;
          failure?: string;
          job?: string;
          next?: { held?: true; ts: bigint; wake?: string };
          stepping: boolean;
          term: number;
          wedge?: string;
        },
        Name
      >;
      flip: FunctionReference<
        "mutation",
        "internal",
        {
          fields: Array<{ kind: any; name: string }>;
          holds?: Array<{
            entry?: { counter: number; nonce: string };
            kind: any;
            name: string;
            rest: number;
            value?: any;
          }>;
          logs?: { held: boolean; logged: boolean };
          refused?: string;
          rowId: string;
          table: string;
          term: number;
        },
        {
          flipped: boolean;
          held: Array<{
            field: string;
            name: string;
            shown: boolean;
            value?: any;
            version?: { counter: number; nonce: string };
          }>;
        },
        Name
      >;
      fold: FunctionReference<
        "mutation",
        "internal",
        {
          fields: Array<{
            held: {
              heads: Array<{
                count?: number;
                from?: number;
                path: string;
                table: string;
              }>;
              value?: any;
            };
            kind: any;
            name: string;
            seen: string;
          }>;
          holds?: Array<{
            entry?: { counter: number; nonce: string };
            kind: any;
            name: string;
            rest: number;
            value?: any;
          }>;
          job?: string;
          limit?: number;
          room?: string;
          rowId: string;
          table: string;
        },
        {
          control?: string;
          fields: Array<{
            adopted?: true;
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
                  path: Array<string | number>;
                  removed: number;
                  rich: boolean;
                  unit: number;
                }
              | {
                  key: string;
                  kind: "key";
                  path: Array<string | number>;
                  value?: any;
                }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string | number>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string | number>; value?: any }
              | {
                  at: number;
                  kind: "splice";
                  path: Array<string | number>;
                  placed: Array<any>;
                  removed: number;
                }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string | number>;
                  present: boolean;
                }
            >;
            field: string;
            name: string;
            named: Array<{ id: string; lineage: string; table: string }>;
            shows?: true;
          }>;
          held: Array<{
            field: string;
            name: string;
            shown: boolean;
            value?: any;
            version?: { counter: number; nonce: string };
          }>;
          more: boolean;
          rows: number;
          term: number;
        },
        Name
      >;
      hand: FunctionReference<
        "mutation",
        "internal",
        {
          control?: string;
          digests: Array<{ digest: string; field: string }>;
          job: string;
          narrowed?: number;
          rowId: string;
          table: string;
          term: number;
        },
        null,
        Name
      >;
      hosted: FunctionReference<
        "mutation",
        "internal",
        {
          bump: Array<{ rowId: string; table: string }>;
          handles?: { remint: string; run: string };
          rooms?: Array<{
            cells: Array<string>;
            room?: string;
            rowId: string;
            table: string;
          }>;
          writes: Array<{
            digest: string;
            field: string;
            head?: any;
            headDigest?: string;
            heads?: Array<{
              count?: number;
              from?: number;
              path: string;
              table: string;
            }>;
            held?: any;
            ids?: Array<{
              count?: number;
              from?: number;
              path: string;
              table: string;
            }>;
            kind: any;
            owner: { name: string; rowId: string; table: string };
            written?: any;
          }>;
        },
        | null
        | "reminting"
        | {
            logged: Array<{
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
                    path: Array<string | number>;
                    removed: number;
                    rich: boolean;
                    unit: number;
                  }
                | {
                    key: string;
                    kind: "key";
                    path: Array<string | number>;
                    value?: any;
                  }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string | number>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string | number>; value?: any }
                | {
                    at: number;
                    kind: "splice";
                    path: Array<string | number>;
                    placed: Array<any>;
                    removed: number;
                  }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string | number>;
                    present: boolean;
                  }
              >;
              digest: string;
              field: string;
              log: string;
            }>;
            named: Array<{ id: string; lineage: string; table: string }>;
            woken: Array<string>;
          },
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
        {
          held?: Array<{ lineage: string; table: string }>;
          rows: Array<{ lineage: string; table: string }>;
        },
        Array<string | null>,
        Name
      >;
      owed: FunctionReference<
        "query",
        "internal",
        {
          identity?: string;
          rows: Array<{ counter: number; field: string; replica: string }>;
        },
        {
          controls: Array<{
            failure?: string;
            field: string;
            name: string;
            table: string;
          }>;
          owed: Array<number>;
        },
        Name
      >;
      push: FunctionReference<
        "mutation",
        "internal",
        {
          admission?: null | {
            _id: string;
            acked?: number;
            clock: number;
            identity?: string;
            readyThrough: number;
            root?: string;
            sealed?: true;
            writer: string;
          };
          heads?: {
            after: { bytesWritten: number; documentsWritten: number };
            born: Array<Array<{ rowId: string; table: string }>>;
            forget: Array<string>;
            identity?: string;
            places: Array<
              Array<{
                field: string;
                kind: any;
                name: string;
                row: {
                  bytes: number;
                  digest: string;
                  entries?: any;
                  entry?: { counter: number; nonce: string };
                  framed: {
                    absent?: true;
                    base: number;
                    row: string;
                    stored: number;
                  };
                  gone?: true;
                  present: boolean;
                  rest: number;
                  room?: string;
                  value: any;
                };
                rowId: string;
                table: string;
              }>
            >;
            records: Array<{
              argued?: true;
              counter: number;
              held: Array<
                Array<{
                  argument?: string;
                  counter: number;
                  declared?: string;
                  edit?: ArrayBuffer;
                  emptied?: true;
                  field: string;
                  left:
                    | { kind: "removed" }
                    | { kind: "unwritten"; lifted?: true }
                    | {
                        digest: string;
                        kind: "wrote";
                        names?: true;
                        restored?: true;
                        spelled?: string;
                        value?: any;
                      };
                  name: string;
                  pair: {
                    control?: { counter: number; nonce: string };
                    row?: { counter: number; nonce: string };
                    seed?: string;
                  };
                  rowId: string;
                  rows: Array<{ address: Array<string>; row: ArrayBuffer }>;
                  table: string;
                }>
              >;
              wrote: Array<Array<{ rowId: string; table: string }>>;
            }>;
            spelled: Array<Array<{ id: string; lineage: string }>>;
            whole: boolean;
            writer: string;
          };
          records: Array<{
            acked: number;
            admits?: Array<{ principal: string; row: string; table: string }>;
            adopted: Array<{
              field: string;
              kind: any;
              owner: { name: string; rowId: string; table: string };
              step: { digest: string; row?: ArrayBuffer };
            }>;
            beyond?: {
              deleted: number;
              files: number;
              plain: number;
              removed: number;
            };
            bump: Array<Array<{ rowId: string; table: string }>>;
            clock: number;
            effects?: {
              inserts: string;
              revisions: Array<{ ordinal: number; revId: string }>;
              schedules: Array<{ id: string; ordinal: number }>;
              uploads: Array<{ ordinal: number; url: string }>;
            };
            envelope: {
              args: any;
              functionName: string;
              idPaths: any;
              inserts: string;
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
            fence: Array<Array<{ rowId: string; table: string }>>;
            fields: Array<{
              at?: number;
              cap?: string;
              compile?: {
                digest?: string;
                head?: any;
                heads?: Array<{
                  count?: number;
                  from?: number;
                  path: string;
                  table: string;
                }>;
                ids?: Array<{
                  count?: number;
                  from?: number;
                  path: string;
                  table: string;
                }>;
                written?: any;
              };
              field: string;
              held?: { value?: any } | { digest: string; unmoved: boolean };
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
                    path: Array<string | number>;
                    removed: number;
                    rich: boolean;
                    unit: number;
                  }
                | {
                    key: string;
                    kind: "key";
                    path: Array<string | number>;
                    value?: any;
                  }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string | number>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string | number>; value?: any }
                | {
                    at: number;
                    kind: "splice";
                    path: Array<string | number>;
                    placed: Array<any>;
                    removed: number;
                  }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string | number>;
                    present: boolean;
                  }
              >;
              started: boolean;
              upTo?: bigint;
              wake?: string;
            }>;
            filed: Array<string>;
            from?: number;
            identity?: string;
            keyed?: Array<
              Array<{
                address: Array<string>;
                at: number;
                field: string;
                more?: true;
                row: ArrayBuffer;
              }>
            >;
            minted: number;
            outcome: "merge" | "head" | "none" | "rejected" | "limitExceeded";
            rendering: boolean;
            room?: {
              claims?: Array<{
                cells: Array<{ cell: string; rowId: string; table: string }>;
                counter: number;
                frame: {
                  arrivals?: Array<{ rowId: string; table: string }>;
                  header: ArrayBuffer;
                  room: string;
                  signature: ArrayBuffer;
                };
                writer: string;
              }>;
              frames?: Array<{
                arrivals?: Array<{ rowId: string; table: string }>;
                header: ArrayBuffer;
                room: string;
                signature: ArrayBuffer;
              }>;
              plain?: true;
              read?: Array<string>;
              sealed?: Array<{ handle: string; row: string; table: string }>;
              units?: Array<{
                cells: Array<string>;
                room?: string;
                rowId: string;
                table: string;
                unit: string;
              }>;
            };
            root: string;
            rows: Array<ArrayBuffer>;
            seq: number;
            starts?: Array<{
              digest: string;
              field: string;
              ids?: Array<{
                count?: number;
                from?: number;
                path: string;
                table: string;
              }>;
              kind: any;
              owner: { name: string; rowId: string; table: string };
              written?: any;
            }>;
            writer: ArrayBuffer;
          }>;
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
              opened?: bigint;
              rows: Array<{
                refused?: true;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
              shown: ArrayBuffer;
            };
          }>;
        },
        {
          heads?: {
            entered: Array<
              Array<{
                kind: any;
                name: string;
                present: boolean;
                rowId: string;
                table: string;
                value?: any;
                version: { counter: number; nonce: string };
              }>
            >;
            landed: Array<
              Array<{
                chunks:
                  | {
                      kind: "unstarted";
                      own?: number;
                      row: {
                        digest: string;
                        version?: { counter: number; nonce: string };
                      };
                    }
                  | {
                      chunks: Array<{ chunk: ArrayBuffer; inc: number }>;
                      control: { counter: number; nonce: string };
                      directory?: ArrayBuffer;
                      kind: "started";
                      maps: Array<ArrayBuffer>;
                      members?: Array<{
                        index?: number;
                        next?: {
                          from: number;
                          index?: number;
                          ready?: number;
                          status: null | { counter: number; through?: number };
                          writer: string;
                        };
                        ready?: number;
                        sealed?: true;
                        status: null | { counter: number; through?: number };
                        writer: string;
                      }>;
                      nested: Array<{
                        address: Array<string>;
                        directory?: ArrayBuffer;
                        router: ArrayBuffer;
                      }>;
                      own?: number;
                      raw?: any;
                      router: ArrayBuffer;
                      row: {
                        digest: string;
                        version?: { counter: number; nonce: string };
                      };
                      seed: string;
                      seeded?: { counter: number; nonce: string };
                      status: null | { counter: number; through?: number };
                    };
                field: string;
              }>
            >;
            records: Array<{
              counter: number;
              held: Array<
                Array<{
                  code?: string;
                  correction?: ArrayBuffer;
                  rows?: Array<
                    Array<{ address: Array<string>; row: ArrayBuffer }>
                  >;
                  verdict: "applied" | "reminted" | "replaced" | "refused";
                }>
              >;
            }>;
            woken: Array<Array<{ rowId: string; table: string }>>;
          };
          records: Array<{
            admission: null | {
              _id: string;
              acked?: number;
              clock: number;
              identity?: string;
              readyThrough: number;
              root?: string;
              sealed?: true;
              writer: string;
            };
            bare?: Array<
              Array<{ digest: string; field: string; own?: number }>
            >;
            born: Array<Array<string>>;
            clock?: number;
            effects?: {
              inserts?: string;
              revisions?: Array<{ ordinal: number; revId: string }>;
              schedules?: Array<{ id: string; ordinal: number }>;
              uploads?: Array<{ ordinal: number; url: string }>;
            };
            error?: {
              code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
              data?: any;
              reason?: string;
              refusal?: "limitExceeded";
            };
            fields?: Array<{ field: string }>;
            held?: {
              code?: string;
              corrections?: Array<
                Array<{ at: number; correction: ArrayBuffer }>
              >;
              each: string;
              keyed?: Array<
                Array<{
                  address: Array<string>;
                  at: number;
                  field: string;
                  more?: true;
                  row: ArrayBuffer;
                }>
              >;
            };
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
              | "unbound"
              | "taken"
              | "held";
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
                    path: Array<string | number>;
                    removed: number;
                    rich: boolean;
                    unit: number;
                  }
                | {
                    key: string;
                    kind: "key";
                    path: Array<string | number>;
                    value?: any;
                  }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string | number>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string | number>; value?: any }
                | {
                    at: number;
                    kind: "splice";
                    path: Array<string | number>;
                    placed: Array<any>;
                    removed: number;
                  }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string | number>;
                    present: boolean;
                  }
              >;
              digest?: string;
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
                opened?: bigint;
                rows: Array<{
                  refused?: true;
                  row: ArrayBuffer;
                  seq: number;
                  ts: bigint;
                }>;
                shown: ArrayBuffer;
              };
            }>;
            wait?: {
              backlog: number;
              rowId: string;
              seq: number;
              table: string;
              ts: bigint;
            };
          }>;
          spent: Record<string, number>;
        },
        Name
      >;
      refuse: FunctionReference<
        "mutation",
        "internal",
        {
          acked: number;
          admission?: null | {
            _id: string;
            acked?: number;
            clock: number;
            identity?: string;
            readyThrough: number;
            root?: string;
            sealed?: true;
            writer: string;
          };
          claims?: Array<{
            cells: Array<{ cell: string; rowId: string; table: string }>;
            counter: number;
            frame: {
              arrivals?: Array<{ rowId: string; table: string }>;
              header: ArrayBuffer;
              room: string;
              signature: ArrayBuffer;
            };
            writer: string;
          }>;
          clock: number;
          envelope: {
            args: any;
            functionName: string;
            idPaths: any;
            inserts: string;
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
          from?: number;
          gone: Array<{ fields: Array<string>; rowId: string; table: string }>;
          held?: {
            code?: string;
            corrections?: Array<Array<{ at: number; correction: ArrayBuffer }>>;
            each: string;
            keyed?: Array<
              Array<{
                address: Array<string>;
                at: number;
                field: string;
                more?: true;
                row: ArrayBuffer;
              }>
            >;
          };
          identity?: string;
          keyed?: Array<
            Array<{
              address: Array<string>;
              at: number;
              field: string;
              more?: true;
              row: ArrayBuffer;
            }>
          >;
          minted: number;
          root: string;
          rows: Array<ArrayBuffer>;
          writer: ArrayBuffer;
        },
        {
          admission: null | {
            _id: string;
            acked?: number;
            clock: number;
            identity?: string;
            readyThrough: number;
            root?: string;
            sealed?: true;
            writer: string;
          };
          admitted: boolean;
          bare?: Array<Array<{ digest: string; field: string; own?: number }>>;
          clock?: number;
          effects?: {
            inserts?: string;
            revisions?: Array<{ ordinal: number; revId: string }>;
            schedules?: Array<{ id: string; ordinal: number }>;
            uploads?: Array<{ ordinal: number; url: string }>;
          };
          error?: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
          fields?: Array<{ field: string }>;
          held?: {
            code?: string;
            corrections?: Array<Array<{ at: number; correction: ArrayBuffer }>>;
            each: string;
            keyed?: Array<
              Array<{
                address: Array<string>;
                at: number;
                field: string;
                more?: true;
                row: ArrayBuffer;
              }>
            >;
          };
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
            | "unbound"
            | "taken"
            | "held";
          readyThrough: number;
          stamp?: number;
          wait?: {
            backlog: number;
            rowId: string;
            seq: number;
            table: string;
            ts: bigint;
          };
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
      resent: FunctionReference<
        "mutation",
        "internal",
        {
          admission: null | {
            _id: string;
            acked?: number;
            clock: number;
            identity?: string;
            readyThrough: number;
            root?: string;
            sealed?: true;
            writer: string;
          };
          records: Array<{
            acked: number;
            clock: number;
            envelope: {
              args: any;
              functionName: string;
              idPaths: any;
              inserts: string;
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
            from?: number;
            identity?: string;
            keyed?: Array<
              Array<{
                address: Array<string>;
                at: number;
                field: string;
                more?: true;
                row: ArrayBuffer;
              }>
            >;
            minted: number;
            root: string;
            rows: Array<ArrayBuffer>;
            writer: ArrayBuffer;
          }>;
        },
        Array<{
          bare?: Array<Array<{ digest: string; field: string; own?: number }>>;
          clock?: number;
          effects?: {
            inserts?: string;
            revisions?: Array<{ ordinal: number; revId: string }>;
            schedules?: Array<{ id: string; ordinal: number }>;
            uploads?: Array<{ ordinal: number; url: string }>;
          };
          error?: {
            code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
            data?: any;
            reason?: string;
            refusal?: "limitExceeded";
          };
          fields?: Array<{ field: string }>;
          held?: {
            code?: string;
            corrections?: Array<Array<{ at: number; correction: ArrayBuffer }>>;
            each: string;
            keyed?: Array<
              Array<{
                address: Array<string>;
                at: number;
                field: string;
                more?: true;
                row: ArrayBuffer;
              }>
            >;
          };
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
            | "unbound"
            | "taken"
            | "held";
          readyThrough: number;
          stamp?: number;
          wait?: {
            backlog: number;
            rowId: string;
            seq: number;
            table: string;
            ts: bigint;
          };
        }>,
        Name
      >;
      seal: FunctionReference<
        "mutation",
        "internal",
        { identity?: string; retired: Array<string>; root: string },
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
            proof?: {
              digest: string;
              heads: Array<{
                count?: number;
                from?: number;
                path: string;
                table: string;
              }>;
              kind: any;
              value?: any;
            };
            upTo?: bigint;
          }>;
        },
        Array<{ cap: string; field: string; seeded: boolean; upTo: bigint }>,
        Name
      >;
      tails: FunctionReference<
        "query",
        "internal",
        {
          fields: Array<{
            cursor: { seq: number; ts: bigint } | null;
            field: string;
            own?: string;
            upTo?: bigint;
          }>;
          room: { bytes: number; documents: number; ranges: number };
        },
        Array<{
          cursor: { seq: number; ts: bigint } | null;
          diverged?: true;
          field: string;
          more: boolean;
          named: Array<{ id: string; lineage: string; table: string }>;
          prefix: number;
          rows: Array<{ refused?: true; row: ArrayBuffer }>;
          shown?: number;
          upTo: bigint;
        }>,
        Name
      >;
      unlogged: FunctionReference<
        "query",
        "internal",
        {
          identity?: string;
          rows: Array<{ counter: number; field: string; writer: string }>;
        },
        Array<number>,
        Name
      >;
      view: FunctionReference<
        "query",
        "internal",
        {
          entered: boolean;
          fields: Array<{
            at?: bigint;
            dot?: { counter: number; writer: ArrayBuffer };
            field: string;
            framed?: true;
            holds?: {
              carried?: {
                ids?: Array<{
                  count?: number;
                  from?: number;
                  path: string;
                  table: string;
                }>;
                value?: any;
              };
              digest: string;
              seed?: string;
            };
            kind: any;
            owner?: { rowId: string; table: string };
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
              opened?: bigint;
              rows: Array<{
                refused?: true;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
              shown: ArrayBuffer;
            };
          }>;
          inserting: Array<string>;
        },
        {
          ended?: string;
          fields: Array<{
            adopted?: { digest: string; row?: ArrayBuffer };
            below: boolean;
            chained?: true;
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
                  path: Array<string | number>;
                  removed: number;
                  rich: boolean;
                  unit: number;
                }
              | {
                  key: string;
                  kind: "key";
                  path: Array<string | number>;
                  value?: any;
                }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string | number>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string | number>; value?: any }
              | {
                  at: number;
                  kind: "splice";
                  path: Array<string | number>;
                  placed: Array<any>;
                  removed: number;
                }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string | number>;
                  present: boolean;
                }
            >;
            differs?: true;
            digest?: string;
            full: boolean;
            handed?: {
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
              opened?: bigint;
              rows: Array<{
                refused?: true;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
              shown: ArrayBuffer;
            };
            lagged: boolean;
            named?: Array<{ id: string; lineage: string; table: string }>;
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
                  path: Array<string | number>;
                  removed: number;
                  rich: boolean;
                  unit: number;
                }
              | {
                  key: string;
                  kind: "key";
                  path: Array<string | number>;
                  value?: any;
                }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string | number>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string | number>; value?: any }
              | {
                  at: number;
                  kind: "splice";
                  path: Array<string | number>;
                  placed: Array<any>;
                  removed: number;
                }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string | number>;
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
              opened?: bigint;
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
                  path: Array<string | number>;
                  removed: number;
                  rich: boolean;
                  unit: number;
                }
              | {
                  key: string;
                  kind: "key";
                  path: Array<string | number>;
                  value?: any;
                }
              | {
                  kind: "member";
                  member: any;
                  path: Array<string | number>;
                  present: boolean;
                }
              | { kind: "value"; path: Array<string | number>; value?: any }
              | {
                  at: number;
                  kind: "splice";
                  path: Array<string | number>;
                  placed: Array<any>;
                  removed: number;
                }
              | {
                  field: any;
                  kind: "presence";
                  path: Array<string | number>;
                  present: boolean;
                }
            >;
            unseeded?: true;
            unstated: boolean;
          }>;
        },
        Name
      >;
      walk: FunctionReference<
        "query",
        "internal",
        {
          at: bigint;
          fields: Array<{
            digest: string;
            field: string;
            kind: any;
            owner?: { rowId: string; table: string };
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
              opened?: bigint;
              rows: Array<{
                refused?: true;
                row: ArrayBuffer;
                seq: number;
                ts: bigint;
              }>;
              shown: ArrayBuffer;
            };
          }>;
          inserting: Array<string>;
          records: Array<{
            clock: number;
            counter: number;
            minted: number;
            rows: Array<{ field: number; row?: ArrayBuffer }>;
            seq: number;
          }>;
          writer: ArrayBuffer;
        },
        {
          ended?: string;
          read: {
            bytesRead: number;
            databaseQueries: number;
            documentsRead: number;
          };
          records: Array<
            Array<{
              chained: boolean;
              named?: Array<{ id: string; lineage: string; table: string }>;
              own: Array<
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
                    path: Array<string | number>;
                    removed: number;
                    rich: boolean;
                    unit: number;
                  }
                | {
                    key: string;
                    kind: "key";
                    path: Array<string | number>;
                    value?: any;
                  }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string | number>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string | number>; value?: any }
                | {
                    at: number;
                    kind: "splice";
                    path: Array<string | number>;
                    placed: Array<any>;
                    removed: number;
                  }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string | number>;
                    present: boolean;
                  }
              >;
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
                    path: Array<string | number>;
                    removed: number;
                    rich: boolean;
                    unit: number;
                  }
                | {
                    key: string;
                    kind: "key";
                    path: Array<string | number>;
                    value?: any;
                  }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string | number>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string | number>; value?: any }
                | {
                    at: number;
                    kind: "splice";
                    path: Array<string | number>;
                    placed: Array<any>;
                    removed: number;
                  }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string | number>;
                    present: boolean;
                  }
              >;
              step: Array<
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
                    path: Array<string | number>;
                    removed: number;
                    rich: boolean;
                    unit: number;
                  }
                | {
                    key: string;
                    kind: "key";
                    path: Array<string | number>;
                    value?: any;
                  }
                | {
                    kind: "member";
                    member: any;
                    path: Array<string | number>;
                    present: boolean;
                  }
                | { kind: "value"; path: Array<string | number>; value?: any }
                | {
                    at: number;
                    kind: "splice";
                    path: Array<string | number>;
                    placed: Array<any>;
                    removed: number;
                  }
                | {
                    field: any;
                    kind: "presence";
                    path: Array<string | number>;
                    present: boolean;
                  }
              >;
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
                opened?: bigint;
                rows: Array<{
                  refused?: true;
                  row: ArrayBuffer;
                  seq: number;
                  ts: bigint;
                }>;
                shown: ArrayBuffer;
              };
              unstarted?: true;
            }>
          >;
        },
        Name
      >;
      wedge: FunctionReference<
        "mutation",
        "internal",
        { digest: string; message: string; rowId: string; table: string },
        null,
        Name
      >;
    };
    keyrings: {
      append: FunctionReference<
        "mutation",
        "internal",
        {
          entries: Array<ArrayBuffer>;
          escrows?: Array<{ bytes: ArrayBuffer; invite: string; key: string }>;
          invite?: {
            escrow?: { bytes: ArrayBuffer; key: string };
            token: string;
          };
          principal: string;
          root?: string;
          senders: Array<{ bytes: ArrayBuffer; key: string; sender: string }>;
          stage?: { device: string; entries: Array<ArrayBuffer>; key: string };
          wraps: Array<{
            bytes: ArrayBuffer;
            filed?: true;
            key: string;
            kind: "device" | "link" | "recovery" | "account";
            member: string;
            recipient: ArrayBuffer;
          }>;
        },
        { head: string; length: number; root: string },
        Name
      >;
      entries: FunctionReference<
        "query",
        "internal",
        {
          count: number;
          from: number;
          principal: string;
          root: string;
          token?: string;
          via?: string;
        },
        {
          entries: Array<{ at: number; bytes: ArrayBuffer }>;
          length: number;
          successor?: string;
        },
        Name
      >;
      escrow: FunctionReference<
        "query",
        "internal",
        { principal: string; token: string },
        {
          admitted?: boolean;
          escrow?: { bytes: ArrayBuffer; key: string };
          invite: string;
          root: string;
          row?: string;
          table?: string;
        } | null,
        Name
      >;
      find: FunctionReference<
        "query",
        "internal",
        {
          name?: { row: string; table: string };
          principal: string;
          user?: string;
        },
        Array<string>,
        Name
      >;
      join: FunctionReference<
        "mutation",
        "internal",
        {
          account: string;
          principal: string;
          proof: ArrayBuffer;
          token: string;
        },
        {
          admitted?: boolean;
          escrow?: { bytes: ArrayBuffer; key: string };
          invite: string;
          root: string;
          row?: string;
          table?: string;
        },
        Name
      >;
      recipients: FunctionReference<
        "query",
        "internal",
        {
          after: string;
          count: number;
          key: string;
          principal: string;
          root: string;
          token?: string;
        },
        {
          done: boolean;
          recipients: Array<{
            kind: "device" | "link" | "recovery" | "account";
            member: string;
            recipient: ArrayBuffer;
          }>;
        },
        Name
      >;
      senders: FunctionReference<
        "query",
        "internal",
        {
          after: string;
          count: number;
          key: string;
          principal: string;
          root: string;
        },
        Array<{ bytes: ArrayBuffer; sender: string }>,
        Name
      >;
      wrap: FunctionReference<
        "query",
        "internal",
        { member: string; principal: string; root: string },
        { bytes: ArrayBuffer; key: string; recipient: ArrayBuffer } | null,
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
      forget: FunctionReference<
        "mutation",
        "internal",
        { storageId: string },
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
    };
    receipts: {
      below: FunctionReference<
        "query",
        "internal",
        { through: number; writer: ArrayBuffer },
        boolean,
        Name
      >;
    };
    rev: {
      create: FunctionReference<
        "mutation",
        "internal",
        {
          deleted: boolean;
          replay?: { createdAt: number; mutationId: string };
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
          replay?: { createdAt: number; mutationId: string };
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
        { rows?: Array<{ rowId: string; table: string }> },
        {
          caps: ArrayBuffer;
          key: ArrayBuffer;
          mac: ArrayBuffer;
          units?: Array<{
            rowId: string;
            table: string;
            units: Array<{
              cells: Array<{ cell: string; source: number }>;
              epoch?: ArrayBuffer;
              marks: ArrayBuffer;
              sources: ArrayBuffer;
              unit: string;
            }>;
          }>;
        },
        Name
      >;
      span: FunctionReference<
        "query",
        "internal",
        {},
        { caps: ArrayBuffer; key: ArrayBuffer; mac: ArrayBuffer },
        Name
      >;
      units: FunctionReference<
        "query",
        "internal",
        { rows: Array<{ rowId: string; table: string }> },
        Array<{
          rowId: string;
          table: string;
          units: Array<{
            cells: Array<{ cell: string; source: number }>;
            epoch?: ArrayBuffer;
            marks: ArrayBuffer;
            sources: ArrayBuffer;
            unit: string;
          }>;
        }>,
        Name
      >;
    };
  };
