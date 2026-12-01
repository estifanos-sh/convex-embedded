import { EmbeddedError } from "../lib/error";
import type { Opfs } from "./opfs";
import type { Program } from "./program";
import type { Cold as Rule } from "../../../../docs/spec/runtime/code.yaml";

/**
 * The engine's capability modules: the functions on a capability's paths (sealing, peers, merge,
 * search, Temporal, WebCrypto, files, forms), which `tools/build.ts wasm` moves each into a module
 * of its own that shares the engine's memory, table and globals. The engine calls each through its
 * slot in the table the cold section names, which a small placeholder module the engine carries
 * fills first: every placeholder calls back here once with its module's index, which reads that
 * module from its place in the placed file, compiles and instantiates it, so its element segment
 * writes its functions into their slots, and then calls its slot again. Every later call reaches
 * its slot directly, and none leaves WebAssembly. A module calls the engine's functions through
 * slots of the same table, which the engine's own element segment fills, so it imports only the
 * engine's memory, tables and globals, and the engine exports no function for it ({@link Rule}).
 */
export class Cold {
  private readonly instances: (WebAssembly.Instance | undefined)[] = [];
  private engine: WebAssembly.Exports | undefined;

  constructor(
    private readonly program: Pick<Program, "cold">,
    private readonly opfs: Pick<Opfs, "bytes">,
  ) {}

  /** The instantiated engine's exports, whose memory, tables and globals are all a capability module imports, its slots filled with placeholders. */
  attach(engine: WebAssembly.Exports): void {
    this.engine = engine;
    const { placeholders, table } = this.program.cold;
    new WebAssembly.Instance(new WebAssembly.Module(placeholders), {
      cold: { load: (index: number) => this.load(index), table: engine[table] },
    });
  }

  private load(index: number): void {
    const { engine } = this;
    if (engine === undefined)
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "the engine called a capability module before it was instantiated",
      );
    const { file, modules } = this.program.cold;
    const module = modules[index];
    if (module === undefined)
      throw new EmbeddedError("EMBEDDED_RUNTIME", `the engine called capability module ${index}`);
    if (this.instances[index] !== undefined)
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `the ${module.name} module fills no slot it was called through`,
      );
    const compiled = new WebAssembly.Module(this.opfs.bytes(file, module.at, module.size));
    this.instances[index] = new WebAssembly.Instance(compiled, { primary: engine });
  }
}
