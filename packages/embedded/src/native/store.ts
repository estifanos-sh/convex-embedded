import { CallBinding } from "../storage/call";
import type { Host } from "../storage/host";
import { Lifecycle } from "../storage/lifecycle";
import { CoreRemote } from "../storage/remote";
import { CoreCalls } from "../storage/calls";
import { CoreFiles } from "../storage/files";
import { CoreFunctions } from "../storage/functions";
import { CoreIdentity } from "../storage/identity";
import { StoreReads } from "../storage/reads";
import { CoreSchedule } from "../storage/schedule";
import { CoreScope } from "../storage/scope";
import { CoreWatches } from "../storage/watches";
import type { StoreHandle } from "./handle";

export class MobileBinding extends CallBinding {
  readonly client: CoreRemote;
  readonly lifecycle: Lifecycle;
  readonly watches: CoreWatches;
  readonly calls: CoreCalls;
  readonly schedule: CoreSchedule;
  readonly functions: CoreFunctions;
  readonly files: CoreFiles;
  readonly installs: CoreIdentity;
  readonly scope: CoreScope;

  constructor(native: StoreHandle, host: Host) {
    super(native);
    this.client = new CoreRemote(native.client);
    this.lifecycle = new Lifecycle(native.client);
    this.watches = new CoreWatches(native.client, host);
    this.calls = new CoreCalls(native.client, new StoreReads(this), host);
    this.schedule = new CoreSchedule(native.client, new StoreReads(this));
    this.functions = new CoreFunctions(native.client, new StoreReads(this), host);
    this.files = new CoreFiles(native.client);
    this.installs = new CoreIdentity(native.client, host);
    this.scope = new CoreScope(native.client, host, this.lifecycle);
  }

  override async close(): Promise<void> {
    try {
      await this.client.close();
    } finally {
      await super.close();
    }
  }
}
