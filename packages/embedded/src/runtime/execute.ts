import { EmbeddedUnsupportedError } from "../lib/error";
import type { GenericDataModel, UserIdentity } from "convex/server";
import type { Core } from "./core";
import { Disclosure } from "../schema/disclosure";
import { Reader } from "./database";
import { FileReader } from "./file";
import { Meter } from "./meter";
import type { FunctionPlacement, FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import type { RuntimeScope } from "./registry";
import type { Transaction } from "./transaction";

export interface RunOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: FunctionPlacement;
  remoteScope?: () => boolean;
}

interface QueryRun extends RunOptions {
  /** The arguments were already checked as a Convex object, as the runner's entry checks them. */
  argsChecked?: boolean;
  scope?: RuntimeScope;
  tracker?: ReadTracker;
  tx?: Transaction;
  /** The calling query's meter: a nested query reads within its caller's limits. */
  meter?: Meter;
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
    if (tx === undefined) await core.settle();
    const resolved = core.registry.address(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    fn.callable(ref, "query", options);
    const checked = await fn.resolve(core.store, args, {
      checked: options.argsChecked,
      query: true,
    });
    let storage: FileReader | undefined;
    // A query inside a mutation reads through the mutation's writer, which builds every field.
    const { value, disclosure } = await Disclosure.run((disclosure) => {
      // Each run of the handler is one execution: a run that runs again counts afresh.
      const meter = options.meter ?? new Meter();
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
            meta: {},
            runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
              this.run(childRef, childArgs, {
                ...options,
                meter,
                argsChecked: false,
                scope: resolved.scope,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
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
    });
    for (const [table, fields] of disclosure.read) tracker?.read?.(table, fields);
    return fn.result(value, tx !== undefined);
  }
}
