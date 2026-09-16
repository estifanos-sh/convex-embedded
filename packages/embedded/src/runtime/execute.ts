import type { GenericDataModel, UserIdentity } from "convex/server";
import type { RuntimeStorageWriter } from "../storage/types";
import { namespaceStore } from "./components";
import { createReader, type DatabaseReader } from "./database";
import type { DiagnosticEvent } from "./events";
import { createStorageService, type StorageReaderService, type UploadUrl } from "./file";
import type { FunctionPlacement, FunctionReference } from "./functions";
import type { ReadTracker } from "./query";
import {
  admitArgs,
  ensureSamePlacement,
  ensureVisible,
  kindMismatch,
  resolveFunctionAddress,
  validateReturn,
  type FunctionRegistry,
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

export interface QueryExecutor {
  run(
    this: void,
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope?: RuntimeScope,
    tracker?: ReadTracker,
    db?: DatabaseReader<GenericDataModel>,
    tx?: ScopedMutationTransaction,
    options?: RunOptions,
  ): Promise<unknown>;
}

export function createQueryExecutor(ports: {
  emit(this: void, event: DiagnosticEvent): void;
  objectUrls: Map<string, string>;
  registry: FunctionRegistry;
  rootScope: RuntimeScope;
  store: RuntimeStorageWriter;
  uploadUrls: Map<string, UploadUrl>;
  waitForEntropy(this: void): Promise<void>;
}): QueryExecutor {
  const { emit, objectUrls, registry, rootScope, store, uploadUrls, waitForEntropy } = ports;
  const run: QueryExecutor["run"] = async (
    ref,
    args,
    scope = rootScope,
    tracker,
    db,
    tx,
    options = {},
  ) => {
    if (tx === undefined) await waitForEntropy();
    const resolved = resolveFunctionAddress(ref, scope);
    const scopeStore = namespaceStore(store, resolved.scope.instancePath);
    const fn = await registry.resolve(resolved.scope, resolved.name);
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
            fn.crdtDisclosure,
          ));
    const checked = await admitArgs(scopeStore, fn, args);
    let storageService: StorageReaderService | undefined;
    const result = await fn.handler(
      {
        auth: authService(options.auth ?? null),
        db: activeDb,
        meta: {},
        runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          run(childRef, childArgs, resolved.scope, tracker, activeDb, tx, {
            ...options,
            allowInternal: true,
            callerPlacement: fn.placement,
          }),
        get storage(): StorageReaderService {
          if (fn.placement === "local") {
            throw new Error("Local functions cannot access file storage.");
          }
          return (storageService ??= createStorageService(
            namespaceStore(store, resolved.scope.instancePath),
            uploadUrls,
            objectUrls,
            "reader",
            emit,
          ));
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
