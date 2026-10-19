import type { DataFile } from "./call";
import type { Performer } from "./performer";
import type { StoreReads } from "./reads";
import type { FunctionsSurface } from "./types";

/** The application's functions in the core, over a host's loop. */
export class CoreFunctions implements FunctionsSurface {
  constructor(
    private readonly loop: Performer,
    private readonly reads: StoreReads,
  ) {}

  async install(
    pack: Uint8Array,
    schemaHash: string,
    moduleGraphHash: string,
    data: DataFile,
  ): Promise<void> {
    await this.loop.ask({ kind: "install", pack, schemaHash, moduleGraphHash, data });
  }

  async read(): Promise<unknown[]> {
    const { value } = await this.reads.one({ kind: "functions" }, "value");
    return Array.isArray(value) ? value : [];
  }
}
