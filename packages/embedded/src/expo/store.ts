import { CallBinding, type NativeClock } from "../storage/call";
import type { Host } from "../storage/host";
import { Lifecycle } from "../storage/lifecycle";
import { CoreRemote } from "../storage/remote";
import { CoreCalls } from "../storage/calls";
import { CoreFiles } from "../storage/files";
import { CoreFunctions } from "../storage/functions";
import { CoreIdentity } from "../storage/identity";
import { StoreReads } from "../storage/reads";
import { CoreSchedule } from "../storage/schedule";
import { CoreWatches } from "../storage/watches";
import { ExpoLoop, type NativeCalls } from "./loop";
import type { NativeStoreObject } from "./runtime";

export class ExpoBinding extends CallBinding {
  readonly client: CoreRemote;
  readonly lifecycle: Lifecycle;
  readonly watches: CoreWatches;
  readonly calls: CoreCalls;
  readonly schedule: CoreSchedule;
  readonly functions: CoreFunctions;
  readonly files: CoreFiles;
  readonly installs: CoreIdentity;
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
    this.calls = new CoreCalls(loop.client, new StoreReads(this), host);
    this.schedule = new CoreSchedule(loop.client, new StoreReads(this));
    this.functions = new CoreFunctions(loop.client, new StoreReads(this));
    this.files = new CoreFiles(loop.client);
    this.installs = new CoreIdentity(loop.client, host);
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
