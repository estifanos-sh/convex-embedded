import type { GenericDataModel, UserIdentity } from "convex/server";
import type { Core } from "./core";
import { Reader, type DatabaseReader } from "./database";
import { FileReader } from "./file";
import type { FunctionPlacement, FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import type { RuntimeScope } from "./registry";
import type { Transaction } from "./transaction";

export interface RunOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: FunctionPlacement;
  remoteScope?: boolean | (() => boolean);
}

export interface QueryRun extends RunOptions {
  scope?: RuntimeScope;
  tracker?: ReadTracker;
  db?: DatabaseReader<GenericDataModel>;
  tx?: Transaction;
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
    const { scope = core.scope, tracker, db, tx } = options;
    if (tx === undefined) await core.settle();
    const resolved = core.registry.address(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    fn.callable(ref, "query", options);
    const txDb = tx?.writer(resolved.scope).db;
    const activeDb =
      txDb ??
      (db && resolved.scope.instancePath === scope.instancePath
        ? db
        : new Reader<GenericDataModel>(
            core.store,
            resolved.scope.schema,
            tracker,
            fn.placement === "local" ? "device" : "replicated",
            fn.mergeDisclosure,
          ));
    const checked = await fn.resolve(core.store, args, { query: true });
    let storage: FileReader | undefined;
    const result = await fn.handler(
      {
        auth: { getUserIdentity: async () => options.auth ?? null },
        db: activeDb,
        meta: {},
        runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          this.run(childRef, childArgs, {
            ...options,
            scope: resolved.scope,
            db: activeDb,
            allowInternal: true,
            callerPlacement: fn.placement,
          }),
        get storage(): FileReader {
          if (fn.placement === "local") {
            throw new Error("Local functions cannot access file storage.");
          }
          return (storage ??= new FileReader(core, core.store));
        },
      },
      checked,
    );
    return fn.result(result, tx !== undefined);
  }
}
