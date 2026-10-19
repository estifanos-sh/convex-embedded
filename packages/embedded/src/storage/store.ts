import type { StoreBinding } from "./binding";
import type { RemoteStartOptions, RemoteTick, StoreSchema } from "./types";

/**
 * The runtime's store: the port plus what only this process holds. It keeps no decoded copy of what it read: the engine's block cache keeps
 * the bytes, and a watch's answer the rows it serves.
 */
export class Store<B extends StoreBinding = StoreBinding> implements StoreBinding {
  readonly identity: StoreBinding["identity"];
  readonly doc: StoreBinding["doc"];
  readonly remote: StoreBinding["remote"];

  constructor(readonly binding: B) {
    this.identity = {
      read: () => binding.identity.read(),
      install: (provider, source, replaces, hosted) =>
        binding.identity.install(provider, source, replaces, hosted),
      retire: (provider) => binding.identity.retire(provider),
    };
    this.doc = binding.doc;
    this.remote = {
      start: (options) => this.startRemote(options),
      close: () => binding.remote.close(),
      pull: async (localProgress) => this.observe(await binding.remote.pull(localProgress)),
      identity: () => binding.remote.identity(),
      scope: binding.remote.scope,
      network: (online) => binding.remote.network(online),
      token: binding.remote.token,
    };
    this.clock = binding.clock;
    this.deployment = binding.deployment;
    this.migration = binding.migration;
    this.origin = binding.origin;
    this.mutation = binding.mutation;
    this.blob = binding.blob;
    this.result = binding.result;
    this.field = binding.field;
    this.id = binding.id;
    this.file = binding.file;
    this.upload = binding.upload;
    this.transfer = binding.transfer;
    this.schedule = binding.schedule;
    this.watch = binding.watch;
    this.calls = binding.calls;
    this.functions = binding.functions;
    this.leader = binding.leader;
  }

  readonly clock: StoreBinding["clock"];
  readonly deployment: StoreBinding["deployment"];
  readonly migration: StoreBinding["migration"];
  readonly origin: StoreBinding["origin"];
  readonly mutation: StoreBinding["mutation"];
  readonly blob: StoreBinding["blob"];
  readonly result: StoreBinding["result"];
  readonly field: StoreBinding["field"];
  readonly id: StoreBinding["id"];
  readonly file: StoreBinding["file"];
  readonly upload: StoreBinding["upload"];
  readonly transfer: StoreBinding["transfer"];
  readonly schedule: StoreBinding["schedule"];
  readonly watch: StoreBinding["watch"];
  readonly calls: StoreBinding["calls"];
  readonly functions: StoreBinding["functions"];
  readonly leader: StoreBinding["leader"];

  setup(schema: StoreSchema): Promise<void> {
    return this.binding.setup(schema);
  }

  clear(): Promise<void> {
    return this.binding.clear();
  }

  flush(): Promise<void> {
    return this.binding.flush();
  }

  close(): Promise<void> {
    return this.binding.close();
  }

  private startRemote(options: RemoteStartOptions): Promise<void> {
    const { notify, ...rest } = options;
    return this.binding.remote.start({
      ...rest,
      notify: (tick) => notify?.(this.observe(tick)),
    });
  }

  /** A tick the store produced, without the store's own count of its writes. */
  private observe(tick: RemoteTick): RemoteTick {
    const { storeWrites: _storeWrites, ...observed } = tick;
    return observed;
  }
}
