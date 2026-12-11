import { EmbeddedError } from "../lib/error";
import type { Opfs } from "./opfs";
import type { Program } from "./program";
import type { Cold as Rule } from "../../../../docs/spec/runtime/code.yaml";

/** {@link Rule} */
export class Cold {
  private readonly instances: (WebAssembly.Instance | undefined)[] = [];
  private engine: WebAssembly.Exports | undefined;

  constructor(
    private readonly program: Pick<Program, "cold">,
    private readonly opfs: Pick<Opfs, "bytes">,
  ) {}

  /** {@link Rule} */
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
