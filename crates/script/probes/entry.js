// The probes' pack entry: a registry and a context over the stub core's port, standing in for the
// application's shim (`src/device/shim.ts`), which the engine enters through `__script.run`.
import * as coverage from "./coverage.js";
import { db } from "./db.js";
import * as micro from "./micro.js";
import * as notes from "./notes.js";

const registry = new Map();
for (const [module, exports] of [
  ["micro", micro],
  ["notes", notes],
]) {
  for (const [name, handler] of Object.entries(exports)) registry.set(`${module}:${name}`, handler);
}
for (const row of coverage.rows)
  registry.set(`probe:${row.name}`, async (ctx, args) => coverage.answer(await row.run(ctx, args)));

registry.set("meta:rows", async () =>
  coverage.rows.map(({ group, name, expect, plan }) => ({ group, name, expect, plan })),
);

const ctx = { db };

globalThis.__script = {
  run(name, args) {
    const handler = registry.get(name);
    if (handler === undefined) throw new Error(`no function ${name}`);
    return handler(ctx, args);
  },
};
