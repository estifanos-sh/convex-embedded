import type { StorageBackend, StoreBinding } from "../../../src/storage/binding";
import { NativeStore } from "../../../src/storage/native";
import { Store } from "../../../src/storage/store";
import type { RemoteTransportIngress } from "../../../src/storage/types";
import { type Drawn, FakeBinding } from "./binding";

type Receiver = Exclude<keyof StoreBinding, "setup" | "commit" | "clear" | "close">;

/** The store-level members a test draws over the fake binding; the rest reach the binding. */
export type StoreDrawn = Partial<Pick<StorageBackend, "setup" | "commit" | "clear" | "close">> & {
  [K in Receiver]?: Partial<StoreBinding[K]>;
} & { binding?: Seam };

type Seam = Partial<Pick<FakeWasmStore, "remoteIngress" | "remoteRun">>;

/** The wasm store's transport seam over the fake binding: by default no ingress and no actor. */
export class FakeWasmStore extends NativeStore {
  readonly remoteIngress: RemoteTransportIngress | undefined;
  readonly remoteRun: (() => Promise<void>) | undefined;

  constructor(binding: FakeBinding, seam: Seam = {}) {
    super(binding);
    this.remoteIngress = seam.remoteIngress;
    this.remoteRun = seam.remoteRun;
  }
}

/**
 * The real store adapter over a fake binding, with the store-level members a test draws
 * replacing the adapter's own; what the test never drew fails loudly at the binding.
 */
export class FakeStore extends Store<FakeWasmStore> {
  constructor(drawn: StoreDrawn = {}, binding: Drawn = {}) {
    super(new FakeWasmStore(new FakeBinding(binding), drawn.binding));
    if (drawn.setup) Object.assign(this, { setup: drawn.setup });
    if (drawn.commit) Object.assign(this, { commit: drawn.commit });
    if (drawn.clear) Object.assign(this, { clear: drawn.clear });
    if (drawn.close) Object.assign(this, { close: drawn.close });
    Object.assign(this.clock, drawn.clock);
    Object.assign(this.identity, drawn.identity);
    Object.assign(this.migration, drawn.migration);
    Object.assign(this.origin, drawn.origin);
    Object.assign(this.mutation, drawn.mutation);
    Object.assign(this.doc, drawn.doc);
    Object.assign(this.local, drawn.local);
    Object.assign(this.key, drawn.key);
    Object.assign(this.merge, drawn.merge);
    Object.assign(this.ledger, drawn.ledger);
    Object.assign(this.wal, drawn.wal);
    Object.assign(this.blob, drawn.blob);
    Object.assign(this.result, drawn.result);
    Object.assign(this.id, drawn.id);
    Object.assign(this.file, drawn.file);
    Object.assign(this.upload, drawn.upload);
    Object.assign(this.schedule, drawn.schedule);
    Object.assign(this.remote, drawn.remote);
    Object.assign(this.leader, drawn.leader);
    Object.assign(this.debug, drawn.debug);
  }
}
