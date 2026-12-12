/**
 * A client whose application calls `setAuth` and nothing else, as an app showing its auth
 * spinner does until `useConvexAuth` reports: the client opens its runner, the runner reads the
 * source's token and `onChange` reports, as Convex's `setAuth` builds and connects its sync client
 * (docs/spec/runtime/client.yaml, Signed). The runner here stands in for the core: once opened, it
 * reads the source it was handed and reports the identity admitted. Counted once the event loop
 * has run every turn the client queued: the runner's opens, the token reads and the reports.
 */
import { EmbeddedClient, type EmbeddedRunner } from "../../src/client/client";
import { Trace } from "../../src/client/trace";
import type { AuthSource } from "../../src/storage/types";

export interface Reported {
  readonly opens: number;
  readonly reads: number;
  readonly reports: readonly boolean[];
}

class Stub implements EmbeddedRunner {
  opens = 0;
  reads = 0;
  #source: AuthSource | undefined;
  #opened = false;
  readonly local = { configured: true };
  readonly trace = new Trace("signed");
  readonly changes = { subscribe: () => () => undefined };
  readonly identity = {
    read: async () => ({ identity: null, identityKey: "signed-out" }),
    set: async (source: AuthSource | undefined) => {
      this.#source = source;
      if (this.#opened) await this.admit();
    },
  };
  readonly schema = { read: async () => [] };
  readonly rows = {
    read: async () => ({ rows: [], cursor: null }),
    write: async () => undefined,
    delete: async () => undefined,
    clear: async () => undefined,
  };

  async open(): Promise<void> {
    this.opens += 1;
    this.#opened = true;
    await this.admit();
  }

  private async admit(): Promise<void> {
    const source = this.#source;
    if (source === undefined) return;
    this.reads += 1;
    const token = await source.token(false);
    source.change(token !== null);
  }

  hosted(): boolean {
    return false;
  }
  async query(): Promise<unknown> {
    return null;
  }
  async mutation(): Promise<unknown> {
    return null;
  }
  async action(): Promise<unknown> {
    return null;
  }
  async upload(): Promise<{ storageId: string }> {
    return { storageId: "" };
  }
  async flush(): Promise<void> {}
  async share(): Promise<void> {}
  async report(): Promise<void> {}
  watch(): () => void {
    return () => undefined;
  }
}

export class Signed {
  static async run(): Promise<Reported> {
    const runner = new Stub();
    const client = new EmbeddedClient({ runner });
    const reports: boolean[] = [];
    client.setAuth(
      async () => "e30.eyJpc3MiOiJodHRwczovL2lzc3Vlci50ZXN0Iiwic3ViIjoiYSJ9.a",
      (authenticated) => reports.push(authenticated),
    );
    await new Promise<void>((resolve) => setImmediate(resolve));
    const reported = { opens: runner.opens, reads: runner.reads, reports };
    await client.close();
    return reported;
  }
}
