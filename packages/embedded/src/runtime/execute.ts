import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import type { GenericDataModel, TransactionLimits, UserIdentity } from "convex/server";
import type { Core } from "./core";
import { Disclosure, type Rows } from "../schema/disclosure";
import { Reader } from "./database";
import { lineage } from "./doc";
import { record } from "../lib/record";
import { FileReader } from "./file";
import { Metadata } from "./metadata";
import { Meter } from "./meter";
import type { RunRequest } from "./request";
import { Snapshot } from "./snapshot";
import type { FunctionPlacement, FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import type { RuntimeScope } from "./registry";
import type { Transaction } from "./transaction";

export interface RunOptions {
  allowInternal?: boolean;
  /** The identity the work runs as: the one the core granted it. */
  auth?: UserIdentity | null;
  callerPlacement?: FunctionPlacement;
  /** The token provider the work was made as, whose identity the core must admit first. */
  provider?: number;
  remoteScope?: () => boolean;
  /** The identity partition the work began in; each store operation it makes is fenced to it. */
  partition?: string;
  /** The request the run serves, which every function it calls shares. */
  request?: RunRequest;
  /** Ends the call before it begins: its caller is gone. */
  signal?: AbortSignal;
}

/** What Convex's nested `runQuery` and `runMutation` take beside the arguments. */
export interface NestedOptions {
  transactionLimits?: TransactionLimits;
  useStaleSnapshot?: boolean;
}

interface QueryRun extends RunOptions {
  /** The arguments were already checked as a Convex object, as the runner's entry checks them. */
  argsChecked?: boolean;
  scope?: RuntimeScope;
  tracker?: ReadTracker;
  tx?: Transaction;
  /** The calling query's meter: a nested query reads within its caller's limits. */
  meter?: Meter;
  /** The calling query's snapshot: a nested query reads at its caller's. */
  snapshot?: Snapshot;
  /**
   * The collaborative fields to build in each read, by table, ahead of the handler's first read
   * of them: what the run before it read, which a read builds in the same store call.
   */
  built?: ReadonlyMap<string, ReadonlySet<string>>;
  /**
   * The caller is a mutation, so the arguments may hold its pending commit timestamp: convex-backend
   * `PendingArgsPolicy::Allow` (`crates/udf/src/validation.rs`), which a query calling a query
   * does not pass on.
   */
  pending?: boolean;
}

/** Runs queries: standalone against the store, or inside a mutation's transaction. */
export class Queries {
  constructor(private readonly core: Core) {}

  async run(
    ref: FunctionReference,
    args: Record<string, unknown>,
    options: QueryRun = {},
  ): Promise<unknown> {
    const { core } = this;
    const { scope = core.scope, tracker, tx } = options;
    // A nested query runs inside its caller's span, which settled before it began.
    if (tx === undefined && options.meter === undefined) await core.settle();
    const resolved = core.registry.address(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    fn.callable(ref, "query", options);
    let checked = await fn.resolve(core.store, args, {
      checked: options.argsChecked,
      pending: options.pending,
      query: true,
    });
    // A page of a row's revisions binds its cursors to the row as every replica names it, since
    // a device's cursor is carried to the deployment's run of the same page.
    const where = record(checked.where);
    if (resolved.scope.instancePath === "embedded" && resolved.name === "rev:list" && where)
      checked = {
        ...checked,
        where: {
          ...where,
          lineage: await lineage(core.store, String(where.table), String(where.rowId)),
        },
      };
    let storage: FileReader | undefined;
    // A query inside a mutation reads through the mutation's writer, which builds every field;
    // any other builds a field on its handler's first read of it. The deployment runs a query
    // once, so only the pass that answers is charged: a top-level pass counts on a meter of its
    // own, and a nested pass that runs again (a search the store moved under) rewinds what the
    // last one charged its caller's (or its transaction's) meter.
    const shared = options.meter ?? tx?.meter;
    const mark = shared?.mark();
    const snapshot = options.snapshot ?? tx?.snapshot ?? new Snapshot(core.store.clock);
    const metadata = new Metadata(
      core.store.deployment,
      resolved.name,
      resolved.scope.instancePath,
      "query",
      fn.visibility,
    );
    let passes = 0;
    const rows: Rows = {
      read: (table, at, fields) =>
        core.store.doc.rows.read(
          table,
          at.map(({ id }) => id),
          at.map(({ time }) => time),
          fields,
        ),
      held: (table, ids, fields) => core.store.doc.held(table, ids, fields),
    };
    let ran: Disclosure | undefined;
    const { value, disclosure } = await Disclosure.run(
      (disclosure) => {
        ran = disclosure;
        if (passes++ > 0 && mark !== undefined) shared?.rewind(mark);
        const meter = shared ?? new Meter(core.store);
        const db =
          tx?.writer(resolved.scope) ??
          new Reader<GenericDataModel>(
            core.store,
            resolved.scope.schema,
            tracker,
            fn.placement === "local" ? "device" : "replicated",
            disclosure,
            meter,
          );
        return Promise.resolve(
          fn.handler(
            {
              auth: { getUserIdentity: async () => options.auth ?? null },
              db,
              meta: {
                getFunctionMetadata: async () => metadata.function(),
                getTransactionMetrics: async () => meter.metrics(),
                getDeploymentMetadata: () => metadata.deployment(),
                getSnapshotTs: () => snapshot.read(),
              },
              runQuery: (
                childRef: FunctionReference,
                childArgs: Record<string, unknown> = {},
                nested: NestedOptions = {},
              ) => {
                if (nested.useStaleSnapshot === true) {
                  throw new EmbeddedInvalidArgumentError(
                    "`useStaleSnapshot` is only supported in mutations, not queries.",
                  );
                }
                return meter.within(nested.transactionLimits, () =>
                  this.run(childRef, childArgs, {
                    ...options,
                    meter,
                    snapshot,
                    argsChecked: false,
                    pending: false,
                    scope: resolved.scope,
                    allowInternal: true,
                    callerPlacement: fn.placement,
                  }),
                );
              },
              get storage(): FileReader {
                if (fn.placement === "local") {
                  throw new EmbeddedUnsupportedError("Local functions cannot access file storage.");
                }
                return (storage ??= new FileReader(core, tracker));
              },
            },
            checked,
          ),
        );
      },
      options.built,
      rows,
    ).catch((error: unknown) => {
      // A run that fails on a field the device does not hold yet still read it, whether its
      // handler read it or the row it returned: its watch runs again once the field lands.
      for (const [table, fields] of ran?.read ?? []) tracker?.read?.(table, fields);
      throw error;
    });
    for (const [table, fields] of disclosure.read) tracker?.read?.(table, fields);
    return fn.result(value, tx !== undefined || options.pending === true);
  }
}
