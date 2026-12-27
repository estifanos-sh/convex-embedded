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
      abreast: FunctionReference<
        "query",
        "internal",
        {
          members: Array<string>;
          texts: Array<{
            entry?: { counter: number; nonce: string };
            field: string;
            kind: any;
            named?: {
              adopted: boolean;
              version?: { counter: number; nonce: string };
            };
            row?: { digest: string; value: any };
            rowId: string;
          }>;
          writer?: string;
        },
        {
          mac: ArrayBuffer;
          texts: Array<
            | { kind: "unstarted" }
            | {
                adopted: boolean;
                chunks: Array<{ chunk: ArrayBuffer; inc: number }>;
                control: { counter: number; nonce: string };
                directory?: ArrayBuffer;
                floor?: number;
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
                    writer: string;
                  };
                  ready?: number;
                  sealed?: true;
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
              }
            | { kind: "left"; room: "limit" | "passed" }
          >;
        },
        Name
      >;
      member: FunctionReference<
        "query",
        "internal",
        { identity?: string; writer: string },
        { clock?: number; ready?: number; sealed?: true },
        Name
      >;
      status: FunctionReference<
        "query",
        "internal",
        { field: string; identity?: string; record?: number; writer: string },
        {
          index?: number;
          next?: {
            from: number;
            index?: number;
            ready?: number;
            writer: string;
          };
        },
        Name
      >;
    };
    contracts: {
      identity: FunctionReference<
        "query",
        "internal",
        { answered?: { through?: number; writer: ArrayBuffer } },
        {
          diverged: boolean;
          epoch: { first: boolean; id: string } | null;
          standing: "current" | "reset" | "stalled" | "stale" | "unsealed";
        },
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
        { handles?: { remint: string } },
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
        { head: string; length: number; root: string } | { filed: true },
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
            user?: string;
          };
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
      reserve: FunctionReference<
        "mutation",
        "internal",
        {
          epoch: string | null;
          request: {
            identity?: string;
            localStorageId: string;
            replicaId: string;
            sealed: false | string;
            sha256: string;
            size: number;
          };
        },
        string | null,
        Name
      >;
      seals: FunctionReference<
        "query",
        "internal",
        { caller?: string; storageIds: Array<string> },
        Array<"plain" | "sealed" | { row: string; table: string }>,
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
          call?: { args: any; path: string };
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
            "rejected" | "replaced" | "savepoint" | "displaced" | "delete";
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
          call?: { args: any; path: string };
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
            "rejected" | "replaced" | "savepoint" | "displaced" | "delete";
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
          where: {
            hosted?: string;
            lineage?: string;
            rowId: string;
            table: string;
          };
        },
        {
          continueCursor: string;
          isDone: boolean;
          page: Array<{
            call?: { args: any; path: string };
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
              "rejected" | "replaced" | "savepoint" | "displaced" | "delete";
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
          call?: { args: any; path: string };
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
            "rejected" | "replaced" | "savepoint" | "displaced" | "delete";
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
                call?: { args: any; path: string };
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
                  | "rejected"
                  | "replaced"
                  | "savepoint"
                  | "displaced"
                  | "delete";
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
                origin:
                  | "rejected"
                  | "replaced"
                  | "savepoint"
                  | "displaced"
                  | "delete";
                parentRevId?: string;
                path: string;
                revId: string;
                status: "active" | "retained";
                subject: "call";
              };
        } | null,
        Name
      >;
      placed: FunctionReference<
        "query",
        "internal",
        {
          hosted?: string;
          lineage?: string;
          paginationOpts: {
            cursor: string | null;
            endCursor?: string | null;
            id?: number;
            maximumBytesRead?: number;
            maximumRowsRead?: number;
            numItems: number;
          };
          place: string;
        },
        {
          continueCursor: string;
          isDone: boolean;
          page: Array<
            | {
                call?: { args: any; path: string };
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
                  | "rejected"
                  | "replaced"
                  | "savepoint"
                  | "displaced"
                  | "delete";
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
                origin:
                  | "rejected"
                  | "replaced"
                  | "savepoint"
                  | "displaced"
                  | "delete";
                parentRevId?: string;
                path: string;
                revId: string;
                status: "active" | "retained";
                subject: "call";
              }
          >;
          pageStatus?: "SplitRecommended" | "SplitRequired" | null;
          splitCursor?: string | null;
        },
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
                  call?: { args: any; path: string };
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
                    | "rejected"
                    | "replaced"
                    | "savepoint"
                    | "displaced"
                    | "delete";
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
                  origin:
                    | "rejected"
                    | "replaced"
                    | "savepoint"
                    | "displaced"
                    | "delete";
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
          call?: { args: any; path: string };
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
            "rejected" | "replaced" | "savepoint" | "displaced" | "delete";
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
          origin: "savepoint" | "displaced" | "delete";
          replay?: { createdAt: number; mutationId: string };
          revId?: string;
          rowId: string;
          scope?: string;
          table: string;
          value?: any;
        },
        {
          call?: { args: any; path: string };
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
            "rejected" | "replaced" | "savepoint" | "displaced" | "delete";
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
          call?: { args: any; path: string };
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
            "rejected" | "replaced" | "savepoint" | "displaced" | "delete";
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
        {},
        { mac: ArrayBuffer },
        Name
      >;
      rooted: FunctionReference<
        "query",
        "internal",
        { rows: Array<{ row: string; table: string }> },
        Array<"keyed" | "keyless" | "unrooted">,
        Name
      >;
    };
    writes: {
      ask: FunctionReference<
        "mutation",
        "internal",
        {
          asked: Array<{ counter: number; seed: string }>;
          caller:
            | { identity?: string; kind: "read"; session?: string }
            | { kind: "unread"; session: string };
          epoch: string | null;
          refused?: Array<{
            claims?: Array<{
              cells: Array<{ cell: string; rowId: string; table: string }>;
              counter: number;
              frame: {
                header: ArrayBuffer;
                room: string;
                signature: ArrayBuffer;
              };
              writer: string;
            }>;
            counter: number;
            error: {
              code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
              data?: any;
              reason?: string;
              refusal?: "limitExceeded";
            };
            seed: string;
          }>;
          retired?: Array<string>;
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
            principal: string;
            replaces?: string;
            root?: string;
            senders: Array<{ bytes: ArrayBuffer; key: string; sender: string }>;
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
          standing:
            | {
                kind: "partition";
                partition: string;
                replica: string;
                root?: string;
              }
            | { acked: number; kind: "seat"; replica?: string; seat: string };
          stood?: Array<{
            born: Array<string>;
            keyless: boolean;
            lineaged: boolean;
            row: string;
            seats: Array<string>;
            stands: boolean;
            table: string;
          }>;
        },
        {
          answers: Array<
            | {
                at: bigint;
                kind: "resent";
                readyThrough: number;
                receipt:
                  | {
                      kind: "applied";
                      receipt: {
                        ids?: Array<Array<string | null>>;
                        reminted?: Array<{
                          field: string;
                          rows: Array<
                            Array<{ address: Array<string>; row: ArrayBuffer }>
                          >;
                        }>;
                        revisions?: Array<{ ordinal: number; revId: string }>;
                        schedules?: Array<{ id: string; ordinal: number }>;
                        stamp?: number;
                        uploads?: Array<{ ordinal: number; url: string }>;
                      };
                    }
                  | {
                      error: {
                        code: "EMBEDDED_REJECTED" | "EMBEDDED_INADMISSIBLE";
                        data?: any;
                        reason?: string;
                        refusal?: "limitExceeded";
                      };
                      kind: "refused";
                    };
              }
            | { kind: "acked"; readyThrough: number }
            | { kind: "behind"; readyThrough: number }
            | { kind: "taken"; readyThrough: number }
            | { kind: "reclaimed"; readyThrough: number }
          >;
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
                    floor?: number;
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
                        writer: string;
                      };
                      ready?: number;
                      sealed?: true;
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
                  };
              field: string;
            }>
          >;
          sealed?: Array<string>;
          seat?: string;
          unbound?: true;
        },
        Name
      >;
      bound: FunctionReference<
        "query",
        "internal",
        {
          caller:
            | { identity?: string; kind: "read"; session?: string }
            | { kind: "unread"; session: string };
          standing:
            | {
                kind: "partition";
                partition: string;
                replica: string;
                root?: string;
              }
            | { acked: number; kind: "seat"; replica?: string; seat: string };
        },
        boolean,
        Name
      >;
      cross: FunctionReference<
        "mutation",
        "internal",
        {
          attached?: Array<{
            place: string;
            row: string;
            storageId: string;
            table: string;
          }>;
          audiences: Array<{
            message: string;
            refuse: Array<"keyed" | "keyless" | "unrooted">;
            row: string;
            table: string;
          }>;
          by: "hosted" | "forward" | "push";
          dropped?: ArrayBuffer;
          forwarded?: {
            epoch?: string;
            mutationId: string;
            next?: number;
            outcome:
              | { value: any }
              | {
                  refused: {
                    barred?: "sealed" | "unheld" | "limit";
                    data?: any;
                    message: string;
                  };
                };
            replicaId: string;
          };
          handles?: { remint: string };
          held: Array<
            Array<{
              before: {
                absent?: true;
                entry?: { counter: number; nonce: string };
                value: any;
              };
              field: string;
              kind: any;
              rest: number;
              restored?: true;
              rowId: string;
              table: string;
              written: { kind: "value"; value: any } | { kind: "removed" };
            }>
          >;
          principal?: string;
          push?: {
            admits?: Array<{ principal: string; row: string; table: string }>;
            caller:
              | { identity?: string; kind: "read"; session?: string }
              | { kind: "unread"; session: string };
            carried?: true;
            claims?: Array<{
              cells: Array<{ cell: string; rowId: string; table: string }>;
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
            declined?: true;
            effects: {
              inserts: string;
              revisions: Array<{ ordinal: number; revId: string }>;
              schedules: Array<{ id: string; ordinal: number }>;
              uploads: Array<{ ordinal: number; url: string }>;
            };
            epoch: string | null;
            fields: Array<
              Array<{
                argument?: any;
                before: {
                  absent?: true;
                  entry?: { counter: number; nonce: string };
                  value: any;
                };
                born?: { value: any };
                counter: number;
                emptied?: true;
                field: string;
                gone?: true;
                kind: any;
                name: string;
                pair: {
                  control?: { counter: number; nonce: string };
                  row?: { counter: number; nonce: string };
                  seed?: string;
                };
                respelled?: Array<Array<{ hosted: string; minted: string }>>;
                rest: number;
                restored?: true;
                room?: string;
                rowId: string;
                rows: Array<
                  Array<{ address: Array<string>; row: ArrayBuffer }>
                >;
                table: string;
                written?: { kind: "value"; value: any } | { kind: "removed" };
              }>
            >;
            filed: Array<string>;
            files: Array<{
              ordinal: number;
              sha256: string;
              size: number;
              storageId: string;
            }>;
            frames?: Array<{
              header: ArrayBuffer;
              room: string;
              signature: ArrayBuffer;
            }>;
            housed?: Array<{
              placed?: ArrayBuffer;
              room: string;
              rowId: string;
              table: string;
              units?: Array<{
                cells: Array<{ cell: string; source: number }>;
                marks: ArrayBuffer;
                sources: ArrayBuffer;
                unit: string;
              }>;
            }>;
            images?: {
              rows: Array<{
                lineage: string;
                rowId: string;
                scope?: string;
                table: string;
                value: any;
              }>;
              time: number;
            };
            inserts: string;
            minted: number;
            moved?: { from: number; succeeds: string };
            plain: boolean;
            read: Array<{ cell: string; id: string; table: string }>;
            removals?: Array<{
              member: string;
              members: string;
              row: string;
              table: string;
              user: string;
            }>;
            replayed?: true;
            resealed?: Array<string>;
            retired?: Array<string>;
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
            sealing?: Array<string>;
            seed: string;
            standing:
              | {
                  kind: "partition";
                  partition: string;
                  replica: string;
                  root?: string;
                }
              | { acked: number; kind: "seat"; replica?: string; seat: string };
            stood?: Array<{
              born: Array<string>;
              keyless: boolean;
              lineaged: boolean;
              row: string;
              seats: Array<string>;
              stands: boolean;
              table: string;
            }>;
            units: Array<{
              cells: Array<string>;
              inserted?: true;
              placed?: ArrayBuffer;
              room?: string;
              rowId: string;
              sealed?: Array<{
                audience: string;
                field: string;
                handle: string;
                table: string;
              }>;
              table: string;
              unit: string;
              units?: Array<{
                cells: Array<{ cell: string; source: number }>;
                marks: ArrayBuffer;
                sources: ArrayBuffer;
                unit: string;
              }>;
            }>;
          };
          senders?: Array<{ handle: string; row: string; table: string }>;
        },
        | { kind: "unstamped" }
        | { kind: "reset" }
        | { index: number; kind: "owed" }
        | { at: number; kind: "refused" }
        | {
            held: Array<
              Array<
                | "unchanged"
                | {
                    folded:
                      | { kind: "idle" }
                      | {
                          entered: boolean;
                          kind: "folded";
                          shown: boolean;
                          value?: any;
                          version: { counter: number; nonce: string };
                        };
                    row: {
                      index: number;
                      records: ArrayBuffer;
                      writer: string;
                    };
                  }
              >
            >;
            kind: "crossed";
          }
        | {
            kept:
              | { value: any }
              | {
                  refused: {
                    barred?: "sealed" | "unheld" | "limit";
                    data?: any;
                    message: string;
                  };
                }
              | { reclaimed: true }
              | { moved: true };
            kind: "kept";
          }
        | {
            entered: Array<
              Array<{
                kind: any;
                name: string;
                rowId: string;
                table: string;
                value?: any;
                version: { counter: number; nonce: string };
              }>
            >;
            kind: "wrote";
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
                      value?: any;
                    }
                  | {
                      chunks: Array<{ chunk: ArrayBuffer; inc: number }>;
                      control: { counter: number; nonce: string };
                      directory?: ArrayBuffer;
                      floor?: number;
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
                          writer: string;
                        };
                        ready?: number;
                        sealed?: true;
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
                    };
                field: string;
              }>
            >;
            seat?: string;
            stamp: number;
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
    };
  };
