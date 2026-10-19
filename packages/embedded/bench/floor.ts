// The memory floor probe: one Node process opens the bench application's store on its thread, as
// the Node client runs one, and records what the OS charges it at three points: before the store
// opens, once it is open (the pack installed, idle), and after a first mutation and query. Each
// point is the kernel's `phys_footprint` and its peak, the region breakdown `footprint` reports,
// and, on an addon built with `--heap`, the counting allocator's live and peak bytes. It writes
// `EMBEDDED_FLOOR_OUT/<point>.json` and the footprint breakdowns beside them.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { HeapCounter } from "./linear/counter";
import { Footprint } from "./linear/footprint";
import { Threaded } from "./linear/threaded";

const out = process.env.EMBEDDED_FLOOR_OUT;
const addon = process.env.CONVEX_EMBEDDED_NATIVE;
if (out === undefined || addon === undefined) {
  throw new Error("EMBEDDED_FLOOR_OUT and CONVEX_EMBEDDED_NATIVE name the report and the addon");
}
mkdirSync(out, { recursive: true });
const counter = process.env.EMBEDDED_FLOOR_HEAP === "1" ? HeapCounter.open(addon) : undefined;

const point = (name: string): void => {
  execFileSync("/usr/bin/footprint", [
    "-j",
    join(out, `${name}.footprint.json`),
    "-w",
    String(process.pid),
  ]);
  writeFileSync(
    join(out, `${name}.json`),
    JSON.stringify({ memory: Footprint.read(), heap: counter?.read() }, null, 2),
  );
};

const create = makeFunctionReference<"mutation", Record<string, never>, string>("notes:create");
const text = makeFunctionReference<"query", { id: string }, string | null>("notes:text");

point("before");
const device = new Threaded(join(mkdtempSync(join(tmpdir(), "floor-")), "floor.db"), undefined);
await device.client.open();
point("open");
const id = await device.client.mutation(create, {});
await device.client.query(text, { id });
point("working");
await device.close();
point("closed");
