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
    asks: {
      write: FunctionReference<
        "mutation",
        "internal",
        {
          identity: string;
          released: Array<string>;
          root: string;
          sweep?: { past?: string; rows: number; tag: string };
          written: Array<{ digest: string; slot: string }>;
        },
        { kind: "swept" } | { kind: "owed"; past?: string },
        Name
      >;
    };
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
        { at: bigint; rows: number; seq: number; ts: bigint },
        Name
      >;
      bodies: FunctionReference<
        "query",
        "internal",
        {
          address?: Array<string>;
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
          floor?: number;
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
          identity?: string;
          rows: Array<{
            fields: Array<{
              cap?: string;
              entry?: { counter: number; nonce: string };
              field: string;
              kind: any;
              members?: Array<string>;
              name: string;
              upTo?: bigint;
              value: any;
              version?: { counter: number; nonce: string };
            }>;
            owner: { rowId: string; table: string };
          }>;
          writer?: string;
        },
        {
          costliest: {
            bytesRead: number;
            databaseQueries: number;
            documentsRead: number;
          };
          rows: Array<
            Array<
              | { kind: "unstarted" }
              | {
                  adopted: boolean;
                  chunks: Array<{ chunk: ArrayBuffer; inc: number }>;
                  control: { counter: number; nonce: string };
                  directory?: ArrayBuffer;
                  folded?: number;
                  kind: "started";
                  maps: Array<ArrayBuffer>;
                  members?: Array<{
                    folded?: number;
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
                    docs?: Array<{ chunk: ArrayBuffer; inc: number }>;
                    maps?: Array<ArrayBuffer>;
                    router: ArrayBuffer;
                  }>;
                  own?: number;
                  raw?: any;
                  retired?: number;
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
                  folded?: number;
                  folds: Array<{
                    counter: number;
                    entries: ArrayBuffer;
                    next: number;
                    nonce: string;
                    records: ArrayBuffer;
                  }>;
                  kind: "followed";
                  members?: Array<{
                    folded?: number;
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
              | {
                  kind: "refused";
                  refusal: "capabilityMissing" | "capabilityForeign";
                }
              | { kind: "renew" }
            >
          >;
        },
        Name
      >;
      hosted: FunctionReference<
        "mutation",
        "internal",
        {
          fields: Array<{
            entry?: { counter: number; nonce: string };
            field: string;
            framed: {
              absent?: true;
              base: number;
              owed?: true;
              row: { id: string; table: string };
              stored: number;
              versions: number;
            };
            kind: any;
            name: string;
            rest: number;
            rowId: string;
            table: string;
            value: any;
            written: any;
          }>;
          handles?: { remint: string; run: string };
        },
        | "reset"
        | { reminting: number }
        | Array<
            | "unchanged"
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
                outweighed?: true;
                row: { index: number; records: ArrayBuffer; writer: string };
              }
          >,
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
        { writer: { current: string } | { member: string } },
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
    };
    contracts: {
      identity: FunctionReference<
        "query",
        "internal",
        { answered?: { through?: number; writers: Array<ArrayBuffer> } },
        {
          denied: Array<{
            code: string;
            counter: number;
            field: string;
            writer: string;
          }>;
          diverged: boolean;
          epoch: { first: boolean; id: string } | null;
          standing: "current" | "reset" | "stalled" | "stale" | "unsealed";
        },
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
      read: FunctionReference<
        "query",
        "internal",
        { after?: bigint; principal: string; room: number },
        {
          done: boolean;
          gone: Array<string>;
          rows: Array<{ index: bigint; key: string; relay?: string }>;
          through: bigint;
        },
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
          placed?: ArrayBuffer;
          room?: string;
          rowId: string;
          table: string;
          units?: Array<{
            cells: Array<{ cell: string; source: number }>;
            marks: ArrayBuffer;
            sources: ArrayBuffer;
            unit: string;
          }>;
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
          units: Array<{
            room?: ArrayBuffer;
            rowId: string;
            table: string;
            unit: {
              cells: Array<{ cell: string; source: number }>;
              marks: ArrayBuffer;
              sources: ArrayBuffer;
              unit: string;
            };
          }>;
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
          audiences: Array<{
            refuse: Array<"keyed" | "keyless" | "unrooted">;
            row: string;
            table: string;
          }>;
          dropped?: ArrayBuffer;
          handles?: { remint: string; run: string };
          held: Array<{
            entry?: { counter: number; nonce: string };
            field: string;
            framed: {
              absent?: true;
              base: number;
              owed?: true;
              row: { id: string; table: string };
              stored: number;
              versions: number;
            };
            kind: any;
            name: string;
            rest: number;
            rowId: string;
            table: string;
            value: any;
            written: any;
          }>;
          owed: { bytesWritten?: number; documentsWritten?: number };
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
        | { kind: "reset" }
        | { index: number; kind: "owed" }
        | { at: number; kind: "refused" }
        | {
            held: Array<
              | "unchanged"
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
                  outweighed?: true;
                  row: { index: number; records: ArrayBuffer; writer: string };
                }
            >;
            kind: "hosted";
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
          request:
            | {
                acked: number;
                asked?: Array<{ counter: number; seed: string }>;
                asks?: {
                  past?: string;
                  released: Array<string>;
                  sweep?: string;
                  written: Array<{ digest: string; slot: string }>;
                };
                caps?: true;
                carried?: true;
                contractId: string;
                epoch: string | null;
                from?: number;
                held?: {
                  after?: bigint;
                  forget: Array<string>;
                  members: Array<string>;
                  whole: boolean;
                  writer: string;
                };
                identity?: string;
                partition?: string;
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
                        owed?: true;
                        row: { id: string; table: string };
                        stored: number;
                        versions: number;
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
                record?: {
                  pushed: {
                    args: any;
                    claims?: Array<{
                      cells: Array<{
                        cell: string;
                        rowId: string;
                        table: string;
                      }>;
                      counter: number;
                      frame: {
                        header: ArrayBuffer;
                        room: string;
                        signature: ArrayBuffer;
                      };
                      writer: string;
                    }>;
                    clock: number;
                    counter: number;
                    failed?: {
                      claims?: Array<{
                        cells: Array<{
                          cell: string;
                          rowId: string;
                          table: string;
                        }>;
                        counter: number;
                        frame: {
                          header: ArrayBuffer;
                          room: string;
                          signature: ArrayBuffer;
                        };
                        writer: string;
                      }>;
                      error: {
                        code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
                        data?: any;
                        reason?: string;
                        refusal?: "limitExceeded";
                      };
                      gone?: Array<{ rowId: string; table: string }>;
                    };
                    fields: Array<{
                      argument?: string;
                      cap?: string;
                      expected?: any;
                      field: string;
                      row: ArrayBuffer;
                      rowId: string;
                      seed?: string;
                      table: string;
                      upTo?: bigint;
                    }>;
                    files: Array<{
                      frame: Array<{ function: string; index: number }>;
                      ordinal: number;
                      storageId: string;
                    }>;
                    frames?: Array<{
                      header: ArrayBuffer;
                      room: string;
                      signature: ArrayBuffer;
                    }>;
                    functionName: string;
                    held?: Array<{
                      argument?: string;
                      counter: number;
                      edit?: ArrayBuffer;
                      emptied?: true;
                      field: string;
                      name: string;
                      pair: {
                        control?: { counter: number; nonce: string };
                        row?: { counter: number; nonce: string };
                        seed?: string;
                      };
                      rowId: string;
                      rows: Array<{ address: Array<string>; row: ArrayBuffer }>;
                      table: string;
                    }>;
                    idPaths?: any;
                    inserts: string;
                    logicalFingerprint: string;
                    minted: number;
                    mutationTime: number;
                    oversize?: number;
                    prepared?: true;
                    randomSeed: string;
                    reads?: Array<{ rowId: string; table: string }>;
                    revisionCheckpoints: Array<
                      | {
                          frame: Array<{ function: string; index: number }>;
                          insert?: number;
                          operation: "create" | "retain";
                          ordinal: number;
                          rowId: string;
                          table: string;
                        }
                      | {
                          frame: Array<{ function: string; index: number }>;
                          operation: "restore";
                          ordinal: number;
                          revision: {
                            code?:
                              | "EMBEDDED_CLOSED"
                              | "EMBEDDED_OFFLINE"
                              | "EMBEDDED_DEPENDENCY_FAILED"
                              | "EMBEDDED_PROTOCOL_MISMATCH"
                              | "EMBEDDED_STORAGE"
                              | "EMBEDDED_COMMIT_INDETERMINATE"
                              | "EMBEDDED_STORE_ENDED"
                              | "EMBEDDED_STORE_INCOMPATIBLE"
                              | "EMBEDDED_RUNTIME"
                              | "EMBEDDED_REPLICATION"
                              | "EMBEDDED_DESYNC"
                              | "EMBEDDED_UNSUPPORTED"
                              | "EMBEDDED_UNHELD"
                              | "EMBEDDED_INVALID_ARGUMENT"
                              | "EMBEDDED_INVARIANT"
                              | "EMBEDDED_DEFINITION"
                              | "EMBEDDED_REJECTED"
                              | "EMBEDDED_INADMISSIBLE"
                              | "EMBEDDED_REPLAY_RECLAIMED"
                              | "EMBEDDED_PEER_REFUSED"
                              | "EMBEDDED_SEALED"
                              | "EMBEDDED_HOSTED_INDETERMINATE";
                            createdAt: number;
                            data?: any;
                            deleted: boolean;
                            mutationId: string;
                            origin:
                              "savepoint" | "rejected" | "displaced" | "delete";
                            parentRevId?: string;
                            revId: string;
                            rowId: string;
                            scope?: string;
                            status: "active" | "retained";
                            subject: "row";
                            table: string;
                            value?: any;
                          };
                          rowId: string;
                          table: string;
                        }
                    >;
                    roots?: Array<{
                      entries: Array<ArrayBuffer>;
                      escrows?: Array<{
                        bytes: ArrayBuffer;
                        invite: string;
                        key: string;
                      }>;
                      invite?: {
                        escrow?: { bytes: ArrayBuffer; key: string };
                        token: string;
                      };
                      replaces?: string;
                      root?: string;
                      senders: Array<{
                        bytes: ArrayBuffer;
                        key: string;
                        sender: string;
                      }>;
                      stage?: {
                        device: string;
                        entries: Array<ArrayBuffer>;
                        key: string;
                      };
                      wraps: Array<{
                        bytes: ArrayBuffer;
                        filed?: true;
                        key: string;
                        kind: "device" | "link" | "recovery" | "account";
                        member: string;
                        recipient: ArrayBuffer;
                      }>;
                    }>;
                    rows?: ArrayBuffer;
                    schedules: Array<{ ordinal: number }>;
                    sealed?: Array<{
                      envelope: ArrayBuffer;
                      field: string;
                      reads: Array<ArrayBuffer>;
                      rowId: string;
                      table: string;
                    }>;
                    unfolded?: Array<{
                      field: string;
                      name: string;
                      rowId: string;
                      table: string;
                    }>;
                    uploads: Array<{ ordinal: number }>;
                  };
                  resent?: Array<{
                    entries: Array<ArrayBuffer>;
                    escrows?: Array<{
                      bytes: ArrayBuffer;
                      invite: string;
                      key: string;
                    }>;
                    invite?: {
                      escrow?: { bytes: ArrayBuffer; key: string };
                      token: string;
                    };
                    principal: string;
                    replaces?: string;
                    root?: string;
                    senders: Array<{
                      bytes: ArrayBuffer;
                      key: string;
                      sender: string;
                    }>;
                    stage?: {
                      device: string;
                      entries: Array<ArrayBuffer>;
                      key: string;
                    };
                    unlineaged?: true;
                    wraps: Array<{
                      bytes: ArrayBuffer;
                      filed?: true;
                      key: string;
                      kind: "device" | "link" | "recovery" | "account";
                      member: string;
                      recipient: ArrayBuffer;
                    }>;
                  }>;
                  stood?: Array<{
                    born: Array<string>;
                    keyless: boolean;
                    lineaged: boolean;
                    row: string;
                    seats: Array<string>;
                    stands: boolean;
                    table: string;
                  }>;
                  unrun?: {
                    error: {
                      code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
                      data?: any;
                      reason?: string;
                      refusal?: "limitExceeded";
                    };
                    gone: Array<{
                      fields: Array<string>;
                      rowId: string;
                      table: string;
                    }>;
                  };
                };
                replayed?: true;
                replicaId: string;
                replicaRoot: string;
                retired?: Array<string>;
                rows: Array<Array<{ row: any; rowId: string; table: string }>>;
                run?:
                  | { kind: "ran"; ran: any }
                  | { kind: "prepare" }
                  | {
                      kind: "thrown";
                      thrown: {
                        argued: Array<{ argument: string; digest: string }>;
                        audiences: Array<{
                          message: string;
                          refuse: Array<"keyed" | "keyless" | "unrooted">;
                          row: string;
                          table: string;
                        }>;
                        error: {
                          code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
                          data?: any;
                          reason?: string;
                          refusal?: "limitExceeded";
                        };
                        files: Array<{
                          ordinal: number;
                          sha256: string;
                          size: number;
                          storageId: string;
                        }>;
                      };
                    }
                  | {
                      judgment:
                        | { kind: "stale" }
                        | {
                            error: {
                              code:
                                "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
                              data?: any;
                              reason?: string;
                              refusal?: "limitExceeded";
                            };
                            held?: Array<{
                              code?: string;
                              correction?: ArrayBuffer;
                              rows?: Array<
                                Array<{
                                  address: Array<string>;
                                  row: ArrayBuffer;
                                }>
                              >;
                              verdict:
                                "applied" | "reminted" | "replaced" | "refused";
                            }>;
                            kind: "refused";
                          }
                        | {
                            kind: "held";
                            wait: {
                              backlog: number;
                              rowId: string;
                              seq: number;
                              table: string;
                              ts: bigint;
                            };
                          }
                        | { kind: "again" };
                      kind: "judged";
                    };
                succeeds?: string;
                waited?: { counter: number; rows: number };
              }
            | {
                forwarded: {
                  answered?: { value: any };
                  mutationId: string;
                  next?: number;
                  replicaId: string;
                };
              };
        },
        | {
            answers: Array<{
              at?: bigint;
              bare?: Array<
                Array<{ digest: string; field: string; own?: number }>
              >;
              clock?: number;
              counter?: number;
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
                | "held"
                | "stale";
              readyThrough: number;
              rows: Array<
                | { at: number; fields: any }
                | {
                    fields?: any;
                    refs?: ArrayBuffer;
                    rowId: string;
                    table: string;
                  }
              >;
              same?: Array<number>;
              stamp?: number;
              wait?: {
                backlog: number;
                rowId: string;
                seq: number;
                table: string;
                ts: bigint;
              };
            }>;
            bound:
              | { kind: "filed"; root: string }
              | { kind: "unfiled" }
              | { kind: "unbound" };
            caps?: ArrayBuffer;
            chunks?: Array<
              Array<{
                chunks:
                  | {
                      kind: "unstarted";
                      own?: number;
                      row: {
                        digest: string;
                        version?: { counter: number; nonce: string };
                      };
                      value?: any;
                    }
                  | {
                      chunks: Array<{ chunk: ArrayBuffer; inc: number }>;
                      control: { counter: number; nonce: string };
                      directory?: ArrayBuffer;
                      folded?: number;
                      kind: "started";
                      maps: Array<ArrayBuffer>;
                      members?: Array<{
                        folded?: number;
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
                      retired?: number;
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
            contexts: number;
            final: {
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
              owes: boolean;
              rendered: Array<{
                field: string;
                rowId: string;
                table: string;
                value?: any;
              }>;
              units: Array<{
                room?: ArrayBuffer;
                rowId: string;
                table: string;
                unit: {
                  cells: Array<{ cell: string; source: number }>;
                  marks: ArrayBuffer;
                  sources: ArrayBuffer;
                  unit: string;
                };
              }>;
              woken: Array<Array<{ rowId: string; table: string }>>;
            };
            segments: Array<{ ms: number; name: string }>;
          }
        | { kept: { value: any } | "reclaimed" | null },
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
            bound?: bigint;
            cap?: string;
            cursor: { seq: number; ts: bigint } | null;
            field: string;
            own?: string;
            owner: { name: string; rowId: string; table: string };
            upTo?: bigint;
          }>;
          identity?: string;
          room: { bytes: number; documents: number; ranges: number };
        },
        Array<
          | {
              cursor: { seq: number; ts: bigint } | null;
              diverged?: true;
              field: string;
              more: boolean;
              named: Array<{ id: string; lineage: string; table: string }>;
              prefix: number;
              rows: Array<{ refused?: true; row: ArrayBuffer }>;
              shown?: number;
              upTo: bigint;
            }
          | {
              field: string;
              refusal: "capabilityMissing" | "capabilityForeign";
            }
        >,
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
                mark: string;
                part: number;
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
                mark: string;
                part: number;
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
                mark: string;
                part: number;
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
                mark: string;
                part: number;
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
                  mark: string;
                  part: number;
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
          replaces?: string;
          root?: string;
          senders: Array<{ bytes: ArrayBuffer; key: string; sender: string }>;
          stage?: { device: string; entries: Array<ArrayBuffer>; key: string };
          unlineaged?: true;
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
      reads: FunctionReference<
        "query",
        "internal",
        {
          key: string;
          principal: string;
          reads: Array<{
            key: string;
            read:
              | {
                  args: {
                    count: number;
                    from: number;
                    root: string;
                    token?: string;
                    via?: string;
                  };
                  kind: "entries";
                }
              | { args: { member: string; root: string }; kind: "wrap" }
              | {
                  args: {
                    after: string;
                    count: number;
                    key: string;
                    root: string;
                    token?: string;
                  };
                  kind: "recipients";
                }
              | {
                  args: {
                    after: string;
                    count: number;
                    key: string;
                    root: string;
                  };
                  kind: "senders";
                }
              | {
                  args: {
                    name?: { row: string; table: string };
                    user?: string;
                  };
                  kind: "find";
                }
              | { args: { name: string }; kind: "published" }
              | { args: { token: string }; kind: "escrow" }
              | {
                  args: {
                    count: number;
                    from: number;
                    member?: string;
                    name: { row: string; table: string };
                  };
                  kind: "ring";
                };
          }>;
        },
        Array<
          | { key: string; value: any }
          | { key: string; refused: { data?: any; message: string } }
        >,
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
            sealed: boolean;
            sha256: string;
            size: number;
          };
        },
        string | null,
        Name
      >;
      sealed: FunctionReference<
        "query",
        "internal",
        { storageIds: Array<string> },
        Array<string>,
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
          scope?: string;
          table: string;
          value?: any;
        },
        {
          code?:
            | "EMBEDDED_CLOSED"
            | "EMBEDDED_OFFLINE"
            | "EMBEDDED_DEPENDENCY_FAILED"
            | "EMBEDDED_PROTOCOL_MISMATCH"
            | "EMBEDDED_STORAGE"
            | "EMBEDDED_COMMIT_INDETERMINATE"
            | "EMBEDDED_STORE_ENDED"
            | "EMBEDDED_STORE_INCOMPATIBLE"
            | "EMBEDDED_RUNTIME"
            | "EMBEDDED_REPLICATION"
            | "EMBEDDED_DESYNC"
            | "EMBEDDED_UNSUPPORTED"
            | "EMBEDDED_UNHELD"
            | "EMBEDDED_INVALID_ARGUMENT"
            | "EMBEDDED_INVARIANT"
            | "EMBEDDED_DEFINITION"
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED"
            | "EMBEDDED_PEER_REFUSED"
            | "EMBEDDED_SEALED"
            | "EMBEDDED_HOSTED_INDETERMINATE";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          rowId: string;
          scope?: string;
          status: "active" | "retained";
          subject: "row";
          table: string;
          value?: any;
        },
        Name
      >;
      dismiss: FunctionReference<
        "mutation",
        "internal",
        { revId: string },
        null,
        Name
      >;
      get: FunctionReference<
        "query",
        "internal",
        { disclose?: boolean; revId: string; rowId: string; table: string },
        {
          code?:
            | "EMBEDDED_CLOSED"
            | "EMBEDDED_OFFLINE"
            | "EMBEDDED_DEPENDENCY_FAILED"
            | "EMBEDDED_PROTOCOL_MISMATCH"
            | "EMBEDDED_STORAGE"
            | "EMBEDDED_COMMIT_INDETERMINATE"
            | "EMBEDDED_STORE_ENDED"
            | "EMBEDDED_STORE_INCOMPATIBLE"
            | "EMBEDDED_RUNTIME"
            | "EMBEDDED_REPLICATION"
            | "EMBEDDED_DESYNC"
            | "EMBEDDED_UNSUPPORTED"
            | "EMBEDDED_UNHELD"
            | "EMBEDDED_INVALID_ARGUMENT"
            | "EMBEDDED_INVARIANT"
            | "EMBEDDED_DEFINITION"
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED"
            | "EMBEDDED_PEER_REFUSED"
            | "EMBEDDED_SEALED"
            | "EMBEDDED_HOSTED_INDETERMINATE";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          row?: { fields: any; id: string };
          rowId: string;
          scope?: string;
          status: "active" | "retained";
          subject: "row";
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
              | "EMBEDDED_CLOSED"
              | "EMBEDDED_OFFLINE"
              | "EMBEDDED_DEPENDENCY_FAILED"
              | "EMBEDDED_PROTOCOL_MISMATCH"
              | "EMBEDDED_STORAGE"
              | "EMBEDDED_COMMIT_INDETERMINATE"
              | "EMBEDDED_STORE_ENDED"
              | "EMBEDDED_STORE_INCOMPATIBLE"
              | "EMBEDDED_RUNTIME"
              | "EMBEDDED_REPLICATION"
              | "EMBEDDED_DESYNC"
              | "EMBEDDED_UNSUPPORTED"
              | "EMBEDDED_UNHELD"
              | "EMBEDDED_INVALID_ARGUMENT"
              | "EMBEDDED_INVARIANT"
              | "EMBEDDED_DEFINITION"
              | "EMBEDDED_REJECTED"
              | "EMBEDDED_INADMISSIBLE"
              | "EMBEDDED_REPLAY_RECLAIMED"
              | "EMBEDDED_PEER_REFUSED"
              | "EMBEDDED_SEALED"
              | "EMBEDDED_HOSTED_INDETERMINATE";
            createdAt: number;
            data?: any;
            deleted: boolean;
            mutationId: string;
            origin: "savepoint" | "rejected" | "displaced" | "delete";
            parentRevId?: string;
            revId: string;
            row?: { fields: any; id: string };
            rowId: string;
            scope?: string;
            status: "active" | "retained";
            subject: "row";
            table: string;
            value?: any;
          }>;
          pageStatus?: "SplitRecommended" | "SplitRequired" | null;
          splitCursor?: string | null;
        },
        Name
      >;
      newest: FunctionReference<
        "query",
        "internal",
        { disclose?: boolean; rowIds: Array<string>; table: string },
        Array<{
          code?:
            | "EMBEDDED_CLOSED"
            | "EMBEDDED_OFFLINE"
            | "EMBEDDED_DEPENDENCY_FAILED"
            | "EMBEDDED_PROTOCOL_MISMATCH"
            | "EMBEDDED_STORAGE"
            | "EMBEDDED_COMMIT_INDETERMINATE"
            | "EMBEDDED_STORE_ENDED"
            | "EMBEDDED_STORE_INCOMPATIBLE"
            | "EMBEDDED_RUNTIME"
            | "EMBEDDED_REPLICATION"
            | "EMBEDDED_DESYNC"
            | "EMBEDDED_UNSUPPORTED"
            | "EMBEDDED_UNHELD"
            | "EMBEDDED_INVALID_ARGUMENT"
            | "EMBEDDED_INVARIANT"
            | "EMBEDDED_DEFINITION"
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED"
            | "EMBEDDED_PEER_REFUSED"
            | "EMBEDDED_SEALED"
            | "EMBEDDED_HOSTED_INDETERMINATE";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          row?: { fields: any; id: string };
          rowId: string;
          scope?: string;
          status: "active" | "retained";
          subject: "row";
          table: string;
          value?: any;
        } | null>,
        Name
      >;
      notice: FunctionReference<
        "query",
        "internal",
        { place: string },
        {
          place: string;
          refusal:
            | {
                code?:
                  | "EMBEDDED_CLOSED"
                  | "EMBEDDED_OFFLINE"
                  | "EMBEDDED_DEPENDENCY_FAILED"
                  | "EMBEDDED_PROTOCOL_MISMATCH"
                  | "EMBEDDED_STORAGE"
                  | "EMBEDDED_COMMIT_INDETERMINATE"
                  | "EMBEDDED_STORE_ENDED"
                  | "EMBEDDED_STORE_INCOMPATIBLE"
                  | "EMBEDDED_RUNTIME"
                  | "EMBEDDED_REPLICATION"
                  | "EMBEDDED_DESYNC"
                  | "EMBEDDED_UNSUPPORTED"
                  | "EMBEDDED_UNHELD"
                  | "EMBEDDED_INVALID_ARGUMENT"
                  | "EMBEDDED_INVARIANT"
                  | "EMBEDDED_DEFINITION"
                  | "EMBEDDED_REJECTED"
                  | "EMBEDDED_INADMISSIBLE"
                  | "EMBEDDED_REPLAY_RECLAIMED"
                  | "EMBEDDED_PEER_REFUSED"
                  | "EMBEDDED_SEALED"
                  | "EMBEDDED_HOSTED_INDETERMINATE";
                createdAt: number;
                data?: any;
                deleted: boolean;
                mutationId: string;
                origin: "savepoint" | "rejected" | "displaced" | "delete";
                parentRevId?: string;
                revId: string;
                rowId: string;
                scope?: string;
                status: "active" | "retained";
                subject: "row";
                table: string;
                value?: any;
              }
            | {
                code?:
                  | "EMBEDDED_CLOSED"
                  | "EMBEDDED_OFFLINE"
                  | "EMBEDDED_DEPENDENCY_FAILED"
                  | "EMBEDDED_PROTOCOL_MISMATCH"
                  | "EMBEDDED_STORAGE"
                  | "EMBEDDED_COMMIT_INDETERMINATE"
                  | "EMBEDDED_STORE_ENDED"
                  | "EMBEDDED_STORE_INCOMPATIBLE"
                  | "EMBEDDED_RUNTIME"
                  | "EMBEDDED_REPLICATION"
                  | "EMBEDDED_DESYNC"
                  | "EMBEDDED_UNSUPPORTED"
                  | "EMBEDDED_UNHELD"
                  | "EMBEDDED_INVALID_ARGUMENT"
                  | "EMBEDDED_INVARIANT"
                  | "EMBEDDED_DEFINITION"
                  | "EMBEDDED_REJECTED"
                  | "EMBEDDED_INADMISSIBLE"
                  | "EMBEDDED_REPLAY_RECLAIMED"
                  | "EMBEDDED_PEER_REFUSED"
                  | "EMBEDDED_SEALED"
                  | "EMBEDDED_HOSTED_INDETERMINATE";
                createdAt: number;
                data?: any;
                mutationId: string;
                origin: "savepoint" | "rejected" | "displaced" | "delete";
                parentRevId?: string;
                path: string;
                revId: string;
                status: "active" | "retained";
                subject: "call";
              };
        } | null,
        Name
      >;
      refused: FunctionReference<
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
        },
        {
          continueCursor: string;
          isDone: boolean;
          page: Array<{
            place: string;
            refusal:
              | {
                  code?:
                    | "EMBEDDED_CLOSED"
                    | "EMBEDDED_OFFLINE"
                    | "EMBEDDED_DEPENDENCY_FAILED"
                    | "EMBEDDED_PROTOCOL_MISMATCH"
                    | "EMBEDDED_STORAGE"
                    | "EMBEDDED_COMMIT_INDETERMINATE"
                    | "EMBEDDED_STORE_ENDED"
                    | "EMBEDDED_STORE_INCOMPATIBLE"
                    | "EMBEDDED_RUNTIME"
                    | "EMBEDDED_REPLICATION"
                    | "EMBEDDED_DESYNC"
                    | "EMBEDDED_UNSUPPORTED"
                    | "EMBEDDED_UNHELD"
                    | "EMBEDDED_INVALID_ARGUMENT"
                    | "EMBEDDED_INVARIANT"
                    | "EMBEDDED_DEFINITION"
                    | "EMBEDDED_REJECTED"
                    | "EMBEDDED_INADMISSIBLE"
                    | "EMBEDDED_REPLAY_RECLAIMED"
                    | "EMBEDDED_PEER_REFUSED"
                    | "EMBEDDED_SEALED"
                    | "EMBEDDED_HOSTED_INDETERMINATE";
                  createdAt: number;
                  data?: any;
                  deleted: boolean;
                  mutationId: string;
                  origin: "savepoint" | "rejected" | "displaced" | "delete";
                  parentRevId?: string;
                  revId: string;
                  rowId: string;
                  scope?: string;
                  status: "active" | "retained";
                  subject: "row";
                  table: string;
                  value?: any;
                }
              | {
                  code?:
                    | "EMBEDDED_CLOSED"
                    | "EMBEDDED_OFFLINE"
                    | "EMBEDDED_DEPENDENCY_FAILED"
                    | "EMBEDDED_PROTOCOL_MISMATCH"
                    | "EMBEDDED_STORAGE"
                    | "EMBEDDED_COMMIT_INDETERMINATE"
                    | "EMBEDDED_STORE_ENDED"
                    | "EMBEDDED_STORE_INCOMPATIBLE"
                    | "EMBEDDED_RUNTIME"
                    | "EMBEDDED_REPLICATION"
                    | "EMBEDDED_DESYNC"
                    | "EMBEDDED_UNSUPPORTED"
                    | "EMBEDDED_UNHELD"
                    | "EMBEDDED_INVALID_ARGUMENT"
                    | "EMBEDDED_INVARIANT"
                    | "EMBEDDED_DEFINITION"
                    | "EMBEDDED_REJECTED"
                    | "EMBEDDED_INADMISSIBLE"
                    | "EMBEDDED_REPLAY_RECLAIMED"
                    | "EMBEDDED_PEER_REFUSED"
                    | "EMBEDDED_SEALED"
                    | "EMBEDDED_HOSTED_INDETERMINATE";
                  createdAt: number;
                  data?: any;
                  mutationId: string;
                  origin: "savepoint" | "rejected" | "displaced" | "delete";
                  parentRevId?: string;
                  path: string;
                  revId: string;
                  status: "active" | "retained";
                  subject: "call";
                };
          }>;
          pageStatus?: "SplitRecommended" | "SplitRequired" | null;
          splitCursor?: string | null;
        },
        Name
      >;
      remove: FunctionReference<
        "mutation",
        "internal",
        { of: { rowId: string; subject: "row"; table: string }; revId: string },
        null,
        Name
      >;
      restore: FunctionReference<
        "mutation",
        "internal",
        { revId: string; rowId: string; table: string },
        {
          code?:
            | "EMBEDDED_CLOSED"
            | "EMBEDDED_OFFLINE"
            | "EMBEDDED_DEPENDENCY_FAILED"
            | "EMBEDDED_PROTOCOL_MISMATCH"
            | "EMBEDDED_STORAGE"
            | "EMBEDDED_COMMIT_INDETERMINATE"
            | "EMBEDDED_STORE_ENDED"
            | "EMBEDDED_STORE_INCOMPATIBLE"
            | "EMBEDDED_RUNTIME"
            | "EMBEDDED_REPLICATION"
            | "EMBEDDED_DESYNC"
            | "EMBEDDED_UNSUPPORTED"
            | "EMBEDDED_UNHELD"
            | "EMBEDDED_INVALID_ARGUMENT"
            | "EMBEDDED_INVARIANT"
            | "EMBEDDED_DEFINITION"
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED"
            | "EMBEDDED_PEER_REFUSED"
            | "EMBEDDED_SEALED"
            | "EMBEDDED_HOSTED_INDETERMINATE";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          rowId: string;
          scope?: string;
          status: "active" | "retained";
          subject: "row";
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
          scope?: string;
          table: string;
          value?: any;
        },
        {
          code?:
            | "EMBEDDED_CLOSED"
            | "EMBEDDED_OFFLINE"
            | "EMBEDDED_DEPENDENCY_FAILED"
            | "EMBEDDED_PROTOCOL_MISMATCH"
            | "EMBEDDED_STORAGE"
            | "EMBEDDED_COMMIT_INDETERMINATE"
            | "EMBEDDED_STORE_ENDED"
            | "EMBEDDED_STORE_INCOMPATIBLE"
            | "EMBEDDED_RUNTIME"
            | "EMBEDDED_REPLICATION"
            | "EMBEDDED_DESYNC"
            | "EMBEDDED_UNSUPPORTED"
            | "EMBEDDED_UNHELD"
            | "EMBEDDED_INVALID_ARGUMENT"
            | "EMBEDDED_INVARIANT"
            | "EMBEDDED_DEFINITION"
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED"
            | "EMBEDDED_PEER_REFUSED"
            | "EMBEDDED_SEALED"
            | "EMBEDDED_HOSTED_INDETERMINATE";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          rowId: string;
          scope?: string;
          status: "active" | "retained";
          subject: "row";
          table: string;
          value?: any;
        },
        Name
      >;
      scoped: FunctionReference<
        "query",
        "internal",
        { disclose?: boolean; scope: string; table: string },
        {
          code?:
            | "EMBEDDED_CLOSED"
            | "EMBEDDED_OFFLINE"
            | "EMBEDDED_DEPENDENCY_FAILED"
            | "EMBEDDED_PROTOCOL_MISMATCH"
            | "EMBEDDED_STORAGE"
            | "EMBEDDED_COMMIT_INDETERMINATE"
            | "EMBEDDED_STORE_ENDED"
            | "EMBEDDED_STORE_INCOMPATIBLE"
            | "EMBEDDED_RUNTIME"
            | "EMBEDDED_REPLICATION"
            | "EMBEDDED_DESYNC"
            | "EMBEDDED_UNSUPPORTED"
            | "EMBEDDED_UNHELD"
            | "EMBEDDED_INVALID_ARGUMENT"
            | "EMBEDDED_INVARIANT"
            | "EMBEDDED_DEFINITION"
            | "EMBEDDED_REJECTED"
            | "EMBEDDED_INADMISSIBLE"
            | "EMBEDDED_REPLAY_RECLAIMED"
            | "EMBEDDED_PEER_REFUSED"
            | "EMBEDDED_SEALED"
            | "EMBEDDED_HOSTED_INDETERMINATE";
          createdAt: number;
          data?: any;
          deleted: boolean;
          mutationId: string;
          origin: "savepoint" | "rejected" | "displaced" | "delete";
          parentRevId?: string;
          revId: string;
          row?: { fields: any; id: string };
          rowId: string;
          scope?: string;
          status: "active" | "retained";
          subject: "row";
          table: string;
          value?: any;
        } | null,
        Name
      >;
    };
    rows: {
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
      page: FunctionReference<
        "query",
        "internal",
        { slot?: string },
        { ask?: { digest: string; identity: string }; caps: ArrayBuffer },
        Name
      >;
      rooted: FunctionReference<
        "query",
        "internal",
        { rows: Array<{ row: string; table: string }> },
        Array<"keyed" | "keyless" | "unrooted">,
        Name
      >;
      span: FunctionReference<
        "query",
        "internal",
        {},
        { caps: ArrayBuffer },
        Name
      >;
    };
  };
