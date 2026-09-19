import type { GenericDataModel, UserIdentity } from "convex/server";
import { namespaceStore } from "./components";
import type { Core } from "./core";
import { createReader, type DatabaseReader } from "./database";
import { createStorageService, type StorageReaderService } from "./file";
import type { FunctionPlacement, FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import {
  admitArgs,
  ensureSamePlacement,
  ensureVisible,
  kindMismatch,
  resolveFunctionAddress,
  validateReturn,
  type RuntimeScope,
} from "./registry";
import type { ScopedMutationTransaction } from "./transaction";
import { scopedTracker } from "./watch";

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
  tx?: ScopedMutationTransaction;
}

export interface QueryExecutor {
  run(
    this: void,
    ref: FunctionReference,
    args: Record<string, unknown>,
    options?: QueryRun,
  ): Promise<unknown>;
}

export function createQueryExecutor(core: Core): QueryExecutor {
  const run: QueryExecutor["run"] = async (ref, args, options = {}) => {
    const { scope = core.scope, tracker, db, tx } = options;
    if (tx === undefined) await core.settle();
    const resolved = resolveFunctionAddress(ref, scope);
    const scopeStore = namespaceStore(core.store, resolved.scope.instancePath);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    if (fn.kind !== "query") throw kindMismatch(fn, ref, "query");
    ensureVisible(fn, ref, options);
    ensureSamePlacement(fn, ref, options.callerPlacement);
    const txDb = tx?.writer(resolved.scope).db;
    const activeDb =
      txDb ??
      (db && resolved.scope.instancePath === scope.instancePath
        ? db
        : createReader<GenericDataModel>(
            scopeStore,
            resolved.scope.schema,
            scopedTracker(resolved.scope, tracker),
            fn.placement === "local" ? "device" : "replicated",
            fn.mergeDisclosure,
          ));
    const checked = await admitArgs(scopeStore, fn, args);
    let storage: StorageReaderService | undefined;
    const result = await fn.handler(
      {
        auth: authService(options.auth ?? null),
        db: activeDb,
        meta: {},
        runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          run(childRef, childArgs, {
            ...options,
            scope: resolved.scope,
            db: activeDb,
            allowInternal: true,
            callerPlacement: fn.placement,
          }),
        get storage(): StorageReaderService {
          if (fn.placement === "local") {
            throw new Error("Local functions cannot access file storage.");
          }
          return (storage ??= createStorageService(core, "reader", { store: scopeStore }));
        },
      },
      checked,
    );
    return validateReturn(fn, result, tx !== undefined);
  };
  return { run };
}

export function authService(auth: UserIdentity | null): {
  getUserIdentity(): Promise<UserIdentity | null>;
} {
  return {
    async getUserIdentity() {
      return auth;
    },
  };
}
