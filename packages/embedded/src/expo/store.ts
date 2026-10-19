import { CallBinding, type NativeClock } from "../storage/call";
import type { Host } from "../storage/host";
import { Lifecycle } from "../storage/lifecycle";
import { CoreRemote } from "../storage/remote";
import { CoreWatches } from "../storage/watches";
import { ExpoLoop, type NativeCalls } from "./loop";
import type { NativeStoreObject } from "./runtime";

export class ExpoBinding extends CallBinding {
  readonly client: CoreRemote;
  readonly lifecycle: Lifecycle;
  readonly watches: CoreWatches;
  private readonly loop: ExpoLoop;

  constructor(
    private readonly native: NativeStoreObject,
    calls: NativeCalls,
    host: Host,
  ) {
    const loop = new ExpoLoop(native, calls, host);
    super(loop);
    this.loop = loop;
    this.client = new CoreRemote(loop.client);
    this.lifecycle = new Lifecycle(loop.client);
    this.watches = new CoreWatches(loop.client, host);
  }

  override async close(): Promise<void> {
    try {
      await this.client.close();
    } finally {
      await super.close();
    }
  }

  override clock(): NativeClock {
    const calls = super.clock();
    return {
      read: () => {
        this.loop.ensure();
        return this.native.clockRead();
      },
      commitRead: () => calls.commitRead(),
    };
  }
}
