import type { Host } from "./host";
import type { Performer } from "./performer";
import type { StoreReads } from "./reads";
import type { FunctionsSurface, Placed } from "./types";
import type { Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Install } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Install} */
export class CoreFunctions implements FunctionsSurface {
  constructor(
    private readonly loop: Performer,
    private readonly reads: StoreReads,
    private readonly host: Host,
  ) {}

  async install(pack: Placed): Promise<void> {
    await this.loop.ask({ kind: "install", ...pack });
  }

  migrated(listener: (phase: string, records: number) => void): () => void {
    return this.host.migrations.on(listener);
  }

  async read(): Promise<unknown[]> {
    const { value } = await this.reads.one({ kind: "functions" }, "value");
    return Array.isArray(value) ? value : [];
  }
}
