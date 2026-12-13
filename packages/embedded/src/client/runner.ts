import type { UserIdentity } from "convex/server";
import type { AuthSource, TableDef, UploadBody } from "../storage/types";
import type { Source } from "../lib/signal";
import type { Commit } from "./change";
import type { ConnectionFrame } from "./connection";
import type { FunctionReference } from "./functions";
import type { RowPage } from "./rows";
import type { Trace } from "./trace";
import type { OnUpdateCallback, OnUpdateErrorCallback, StopOnUpdate } from "./watch";
import type { Judge, Receipt, Stranded } from "../../../../docs/spec/runtime/tabs.yaml";
import type {
  Online,
  Taken,
  Transition as TransitionLaw,
} from "../../../../docs/spec/queries/watches.yaml";
import type {
  Acted,
  Closed,
  Delivered,
  Flushed,
  Mutated,
  Patched,
  Placed,
  Port,
  Reports,
  Sides,
  Signed,
  Uploaded,
  Window,
} from "../../../../docs/spec/runtime/client.yaml";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Session } from "../../../../docs/spec/runtime/calls.yaml";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type { Once } from "../../../../docs/spec/mutations/scheduler.yaml";
import type { Transition } from "../lib/transition";

/** {@link Port} */
export type Outcome = { value: unknown } | { error: unknown };

export interface RunOptions {
  /** {@link Port} */
  allowInternal?: boolean;
  /** {@link Port} {@link Signed} */
  provider?: number;
  /** {@link Online} */
  hosted?: boolean;
  /** {@link Port} */
  signal?: AbortSignal;
  /** {@link TransitionLaw} */
  landing?: (transition: Transition) => void;
  /** {@link TransitionLaw} */
  settled?: (outcome: Outcome, transition?: Transition) => void;
  /** {@link Patched} */
  patched?: boolean;
}

export interface RunMutationOptions extends RunOptions {
  /** {@link Port} {@link Receipt} */
  mutationId?: string;
  /** {@link Receipt} */
  receipt?: string;
  /** {@link Port} */
  parent?: string;
  /** {@link Once} */
  job?: string;
  /** {@link Device} */
  landed?: number;
  /** {@link Taken} */
  taken?: (transition: Transition) => void;
  /** {@link Taken} {@link Closed} */
  took?: () => void;
}

export interface UploadOptions extends RunOptions {
  /** {@link Uploaded} */
  contentType?: string;
}

/** {@link Port} */
export interface Runner {
  readonly identity: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string } | undefined>;
    /** {@link Signed} */
    set(source: AuthSource | undefined): Promise<void>;
  };
  readonly local: { readonly configured: boolean; readonly ready?: Promise<void> };
  /** {@link Placed} {@link Mutated} {@link Stranded} */
  hosted(name: string): boolean | undefined;
  query(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunOptions,
  ): Promise<unknown>;
  mutation(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunMutationOptions,
  ): Promise<unknown>;
  /** {@link Acted} */
  action(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunOptions,
  ): Promise<unknown>;
  /** {@link Uploaded} */
  upload(url: string, body: UploadBody, options?: UploadOptions): Promise<{ storageId: string }>;
  /** {@link Window} */
  readonly schema: { read(): Promise<TableDef[]> };
  /** {@link Window} {@link Port} */
  readonly rows: {
    read(table: string, cursor: string | null, options?: RunOptions): Promise<RowPage>;
    write(
      table: string,
      id: string,
      fields: Record<string, unknown>,
      options?: RunOptions,
    ): Promise<void>;
    delete(table: string, id: string, options?: RunOptions): Promise<void>;
    clear(options?: RunOptions): Promise<void>;
  };
  /** {@link Closed} */
  close?(): Promise<void> | void;
  /** {@link Flushed} */
  flush(): Promise<void>;
  /** {@link Session} */
  share(open: boolean): Promise<void>;
  /** {@link Reports} {@link Observed} */
  report(report: Report, on: boolean): Promise<void>;
  readonly trace: Trace;
  /** {@link Delivered} */
  readonly changes: Source<Commit>;
  /** {@link Sides} */
  readonly connection?: Source<ConnectionFrame>;
  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate;
}

type Leaf = Promise<unknown>;

type Paths<T, P extends string = ""> = {
  [K in keyof T & string]: T[K] extends (...args: never[]) => infer R
    ? R extends Leaf
      ? `${P}${K}`
      : Paths<R, `${P}${K}.`>
    : Paths<T[K], `${P}${K}.`>;
}[keyof T & string];

/** {@link Port} */
/** {@link Reports} */
export type Report = "peers" | "keys";

export type RunnerPath = Paths<
  Required<
    Omit<
      Runner,
      "identity" | "local" | "hosted" | "trace" | "changes" | "connection" | "close" | "watch"
    > & {
      identity: Pick<Runner["identity"], "read">;
    }
  >
>;

type Call<T, P extends string> = P extends `${infer Head}.${infer Rest}`
  ? Head extends keyof T
    ? Call<NonNullable<T[Head]>, Rest>
    : never
  : P extends keyof T
    ? NonNullable<T[P]> extends (...args: infer A) => Promise<infer R>
      ? { args: A; result: R }
      : never
    : never;

/** {@link Port} */
export type RunnerCall<P extends RunnerPath> = Call<Runner, P>;

/** {@link Port} {@link Judge} */
export const REPLAY_SAFE: ReadonlySet<RunnerPath> = new Set<RunnerPath>([
  "identity.read",
  "flush",
  "mutation",
  "query",
]);
