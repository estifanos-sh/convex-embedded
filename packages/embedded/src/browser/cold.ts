import { EmbeddedError } from "../lib/error";
import type { Opfs } from "./opfs";
import type { Program } from "./program";
import type { Cold as Rule } from "../../../../docs/spec/runtime/code.yaml";

/**
 * The engine's cold code: the functions no trained session runs, which `tools/build.ts wasm` moves
 * into a module of its own that shares the engine's memory, tables and globals. The engine calls
 * each through its slot in the table the cold section names, which a small placeholder module the
 * engine carries fills first: every placeholder calls back here once, which reads the cold module
 * from its placed file, compiles and instantiates it, so its element segment writes every cold
 * function into its slot, and then calls its slot again. Every later call reaches its slot
 * directly, and none leaves WebAssembly ({@link Rule}).
 */
export class Cold {
  private instance: WebAssembly.Instance | undefined;
  private engine: WebAssembly.Exports | undefined;

  constructor(
    private readonly program: Pick<Program, "cold">,
    private readonly opfs: Pick<Opfs, "bytes">,
  ) {}

  /** The instantiated engine's exports, which are all the cold module imports, its slots filled with placeholders. */
  attach(engine: WebAssembly.Exports): void {
    this.engine = engine;
    const { placeholders, table } = this.program.cold;
    new WebAssembly.Instance(new WebAssembly.Module(placeholders), {
      cold: { load: () => this.load(), table: engine[table] },
    });
  }

  private load(): void {
    const { engine } = this;
    if (engine === undefined)
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "the engine called cold code before it was instantiated",
      );
    if (this.instance !== undefined)
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "the cold module fills no slot it was called through",
      );
    const compiled = new WebAssembly.Module(this.opfs.bytes(this.program.cold.file));
    this.instance = new WebAssembly.Instance(compiled, { primary: engine });
  }
}
