import type { Signal } from "../../../src/lib/signal";
import type { Commit } from "../../../src/runtime/change";
import type { ConnectionFrame } from "../../../src/runtime/connection";
import type { RunnerDevtools } from "../../../src/runtime/devtools";
import type { Runner } from "../../../src/runtime/runner";
import { Trace } from "../../../src/runtime/trace";
import type { MergeFieldPort } from "../../../src/storage/types";

const undrawn = (path: string) => (): never => {
  throw new Error(`${path} is not drawn on this fake runner`);
};

type Remote = NonNullable<Runner["remote"]>;

/** The runner members a test draws; nested receivers merge member by member over the defaults. */
export interface RunnerDrawn extends Partial<
  Omit<Runner, "identity" | "field" | "remote" | "trace" | "changes" | "connection" | "merge">
> {
  identity?: Partial<Runner["identity"]>;
  field?: Partial<NonNullable<Runner["field"]>>;
  remote?: Partial<Omit<Remote, "identity" | "scope">> & {
    identity?: Partial<Remote["identity"]>;
    scope?: Partial<Remote["scope"]>;
  };
  merge?: Partial<Omit<MergeFieldPort, "change">> & { change?: Partial<MergeFieldPort["change"]> };
  trace?: Trace;
  changes?: Pick<Signal<Commit>, "subscribe">;
  connection?: Pick<Signal<ConnectionFrame>, "subscribe">;
}

/**
 * A runner that traces and reports no changes; every route is local, every run answers
 * `undefined`, and what a test never drew fails loudly when reached.
 */
export class FakeRunner implements Runner {
  readonly identity: Runner["identity"];
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Runner["changes"];
  readonly connection: Runner["connection"];
  readonly remote: Runner["remote"];
  readonly field: Runner["field"];
  readonly doc: Runner["doc"];
  readonly merge: Runner["merge"];
  readonly devtools: RunnerDevtools;
  route: Runner["route"];
  query: Runner["query"];
  mutation: Runner["mutation"];
  action: Runner["action"];
  upload: Runner["upload"];
  invalidate: Runner["invalidate"];
  rerun: Runner["rerun"];
  watch: Runner["watch"];
  close: () => void;

  constructor(drawn: RunnerDrawn = {}) {
    this.identity = {
      read: async () => undefined,
      write: async () => undefined,
      ...drawn.identity,
    };
    this.local = drawn.local ?? { configured: false };
    this.trace = drawn.trace ?? new Trace("fake");
    this.changes = drawn.changes ?? { subscribe: () => () => undefined };
    this.connection = drawn.connection;
    this.remote = drawn.remote && {
      ...drawn.remote,
      identity: { read: async () => undefined, ...drawn.remote.identity },
      scope: { write: async () => undefined, ...drawn.remote.scope },
    };
    this.field = drawn.field && {
      open: undrawn("field.open"),
      settled: () => undefined,
      ...drawn.field,
    };
    this.doc = drawn.doc;
    this.merge = drawn.merge && {
      manifest: { read: undrawn("merge.manifest.read") },
      field: undrawn("merge.field"),
      ...drawn.merge,
      change: {
        list: undrawn("merge.change.list"),
        cursor: undrawn("merge.change.cursor"),
        ...drawn.merge.change,
      },
    };
    this.devtools = drawn.devtools ?? {
      snapshot: undrawn("devtools.snapshot"),
      counts: undrawn("devtools.counts"),
      rows: undrawn("devtools.rows"),
      patch: undrawn("devtools.patch"),
      remove: undrawn("devtools.remove"),
      clear: undrawn("devtools.clear"),
    };
    this.route = drawn.route ?? (async () => ({ execution: "local", placement: "local" }));
    this.query = drawn.query ?? (async () => undefined);
    this.mutation = drawn.mutation ?? (async () => undefined);
    this.action = drawn.action ?? (async () => undefined);
    this.upload = drawn.upload ?? (async () => ({ storageId: "fake" }));
    this.invalidate = drawn.invalidate ?? (() => undefined);
    this.rerun = drawn.rerun ?? (() => undefined);
    this.watch = drawn.watch ?? (() => () => undefined);
    this.close = drawn.close ?? (() => undefined);
  }
}
