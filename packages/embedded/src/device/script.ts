import { commitTsPlaceholder } from "../lib/commit";
import { Context } from "./context/context";
import { refusal } from "./context/values";
import { Port } from "./context/port";
import { Engine } from "./engine";
import { Globals } from "./globals/globals";
import { devtools, DEVTOOLS } from "./devtools";
import { Registry } from "./registry";

/**
 * The device pack's shim: it takes the engine's port and natives, installs the globals Convex's
 * runtime defines, and, once the entry module has imported every function module, registers them
 * and enters the engine at `__script.run`: the function at a Convex path, called with the `ctx`
 * of its kind.
 */
export class Script {
  readonly engine = new Engine();
  readonly port = new Port(this.engine.port);

  constructor() {
    new Globals(this.engine, this.port).install();
  }

  /** Registers `modules`, each a Convex module id's exports, and enters the engine through them. */
  start(modules: Record<string, Record<string, unknown>>): void {
    const registry = new Registry({ ...modules, [DEVTOOLS]: devtools });
    const commitTs = commitTsPlaceholder;
    const context = new Context(this.port, registry, commitTs);
    globalThis.__script = {
      run: (name, args) => {
        const registered = registry.resolve(name);
        const disclosing = context.begin(registered);
        const result = registered.handler(context.for(registered), args);
        return disclosing === undefined
          ? result
          : Promise.resolve(result).then((value) => disclosing.settled(value));
      },
      describe: () => registry.describe(),
      invalid: (value) => refusal(value)?.message ?? "",
      commitTs,
    };
  }
}
