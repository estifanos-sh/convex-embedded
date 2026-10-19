import { commitTsPlaceholder } from "../lib/commit";
import { Context } from "./context/context";
import { refusal } from "./context/values";
import type { Globals } from "./globals/globals";
import { devtools, DEVTOOLS } from "./devtools";
import { Registry } from "./registry";

/**
 * The device pack's shim over the globals `./installed` installed: once the entry module has
 * imported every function module, it registers them and enters the engine at `__script.run`: the function at a Convex path, called with the `ctx`
 * of its kind.
 */
export class Script {
  constructor(readonly globals: Globals) {}

  /** Registers `modules`, each a Convex module id's exports, and enters the engine through them. */
  start(modules: Record<string, Record<string, unknown>>): void {
    const registry = new Registry({ ...modules, [DEVTOOLS]: devtools });
    const commitTs = commitTsPlaceholder;
    const context = new Context(
      this.globals.port,
      this.globals.engine.natives.random,
      registry,
      commitTs,
    );
    globalThis.__script = {
      run: (name, args) => {
        const registered = registry.resolve(name);
        context.begin(registered);
        return registered.handler(context.for(registered), args);
      },
      describe: () => registry.describe(),
      invalid: (value) => refusal(value)?.message ?? "",
      commitTs,
    };
  }
}
