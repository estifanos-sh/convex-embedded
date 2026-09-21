import type { PthreadRegistry } from "../../src/browser/artifact";
import type { OpfsDirectory } from "../../src/browser/opfs";
import type { WorkerRunner } from "../../src/browser/proxy";
import type { StoreRecovery } from "../../src/browser/recovery";
import type { WasmStore } from "../../src/browser/store";
import type { Transport } from "../../src/browser/transport";
import type { Store } from "../../src/storage/store";
import type { Runner } from "../../src/runtime/runner";
import { Trace } from "../../src/runtime/trace";
import type { StorageBackend } from "../../src/storage/binding";
import type { RemoteSurface, RuntimeStorageReader } from "../../src/storage/types";

/** The members of T a fake draws; the rest stay undefined and fail loudly when reached. */
export type Sketch<T> = { [K in keyof T]?: Drawn<T[K]> };
type Drawn<V> = V extends (...args: never[]) => unknown ? V : V extends object ? Sketch<V> : V;

export const worker = (sketch: Sketch<WorkerRunner>): WorkerRunner => sketch as WorkerRunner;

/** Every runner sketch traces and reports changes; a sketch names only what its test draws. */
const drawn = (sketch: Sketch<Runner>): Sketch<Runner> => ({
  trace: new Trace("sketch"),
  changes: { subscribe: () => () => undefined },
  ...sketch,
});

export const runner = (sketch: Sketch<Runner>): Runner => drawn(sketch) as Runner;

export const recovery = (sketch: Sketch<StoreRecovery>): StoreRecovery => sketch as StoreRecovery;

export const opfs = (sketch: Sketch<OpfsDirectory>): OpfsDirectory => sketch as OpfsDirectory;

export const pthreads = (sketch: Sketch<PthreadRegistry>) => sketch as PthreadRegistry;

export const remote = (sketch: Sketch<RemoteSurface>): RemoteSurface => sketch as RemoteSurface;

export const transport = (sketch: Sketch<Transport>): Transport => sketch as Transport;

type BrowserStore = Store<WasmStore>;
export const store = (sketch: Sketch<BrowserStore>): BrowserStore => sketch as BrowserStore;

export const reader = (sketch: Sketch<RuntimeStorageReader>): RuntimeStorageReader =>
  sketch as RuntimeStorageReader;

export const backend = (sketch: Sketch<StorageBackend>): StorageBackend => sketch as StorageBackend;
