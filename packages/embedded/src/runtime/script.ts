import { jsonToConvex } from "convex/values";

import { commitTsPlaceholder } from "../lib/commit";
import { serialized } from "../lib/error";
import { Context } from "./context/context";
import { Handouts } from "./context/handouts";
import { Op } from "./context/port";
import { refusal } from "./context/values";
import type { Globals } from "./globals/globals";
import { devtools, DEVTOOLS } from "./devtools";
import { Keys, KEYS } from "./keys";
import { type Hosted, Registry } from "./registry";
import type { Installed, Recorded } from "../../../../docs/spec/runtime/shim.yaml";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Recorded} {@link Installed} */
export class Script {
  constructor(readonly globals: Globals) {}

  /** {@link Recorded} {@link Installed} */
  start(files: Record<string, string>, hosted: Hosted): void {
    const natives = this.globals.engine.natives.module;
    const registry = new Registry(
      files,
      (file) => natives.evaluate(file),
      { [DEVTOOLS]: devtools, [KEYS]: new Keys(this.globals.port).module },
      hosted,
    );
    const commitTs = commitTsPlaceholder;
    const context = new Context(
      this.globals.port,
      this.globals.engine.natives.random,
      registry,
      commitTs,
    );
    globalThis.__script = {
      run: async (name, args) => {
        const registered = registry.resolve(name);
        const handouts = registered.kind === "query" ? new Handouts() : undefined;
        let ran: unknown;
        try {
          ran = await Promise.resolve(
            registered.handler(
              handouts === undefined
                ? context.for(registered)
                : context.for(registered, 0, handouts),
              args,
            ),
          );
        } catch (thrown) {
          throw serialized(thrown);
        }
        return handouts === undefined ? ran : this.#returned(handouts, ran);
      },
      describe: () => registry.describe(),
      invalid: (value) => refusal(value)?.message ?? "",
      decoded: (text) => jsonToConvex(JSON.parse(text)),
      commitTs,
    };
  }

  /** {@link Unreturned} */
  #returned(handouts: Handouts, result: unknown): unknown {
    const { port, engine } = this.globals;
    const { shim } = engine.natives;
    const { value, ids } = handouts.returned(result, (row, root) => shim.read(row, root));
    port.sync(Op.returned, { ids });
    return value;
  }
}
