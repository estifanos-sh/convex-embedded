import { commitTsPlaceholder } from "../lib/commit";
import { Context } from "./context/context";
import { refusal } from "./context/values";
import type { Globals } from "./globals/globals";
import { devtools, DEVTOOLS } from "./devtools";
import { Registered, Registry } from "./registry";

/**
 * The device pack's shim over the globals `./installed` installed: the entry module registers
 * each function module by the pack module that holds it, which evaluates when a call first
 * reaches it, and enters the engine at `__script.run`: the function at a Convex path, called with
 * the `ctx` of its kind.
 */
export class Script {
  constructor(readonly globals: Globals) {}

  /** Registers `files`, each a Convex module id's pack module, and enters the engine through them. */
  start(files: Record<string, string>): void {
    const natives = this.globals.engine.natives.module;
    const registry = new Registry(files, (file) => natives.evaluate(file), {
      [DEVTOOLS]: devtools,
    });
    const commitTs = commitTsPlaceholder;
    const context = new Context(
      this.globals.port,
      this.globals.engine.natives.random,
      registry,
      commitTs,
    );
    globalThis.__script = {
      run: (name, args) => {
        const enter = (registered: Registered): unknown => {
          context.begin(registered);
          return registered.handler(context.for(registered), args);
        };
        const found = registry.resolve(name);
        return found instanceof Registered ? enter(found) : found.then(enter);
      },
      describe: () => registry.describe(),
      invalid: (value) => refusal(value)?.message ?? "",
      commitTs,
    };
  }
}
