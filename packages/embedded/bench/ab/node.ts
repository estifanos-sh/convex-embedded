import { mkdir, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";

import { makeFunctionReference } from "convex/server";
import { embeddedManifest, embeddedSchema, localModules, modules } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { WsDialer } from "../../src/node/socket";
import { NodeTransfer } from "../../src/node/transfer";
import { tables } from "../../src/runtime/database";
import { ProcessClient } from "../../src/runtime/process";
import { Value } from "../../src/runtime/value";
import { Artifact } from "../../src/storage/artifact";
import type { StoreBinding } from "../../src/storage/binding";
import { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import { CASES } from "./cases";
import { Crossings } from "./crossings";
import type { Host } from "./host";
import { type Case, type Pair, Pairs, type Paired } from "./pairs";
import { Table } from "./table";

const require = createRequire(import.meta.url);

/**
 * The JavaScript heap's held bytes and a full collection, where the process exposes collection
 * (`--expose-gc`): what a side leaves on the heap is read between them.
 */
function heap(): { held?: () => number; collect?: () => void } {
  const collect: unknown = Reflect.get(globalThis, "gc");
  if (typeof collect !== "function") return {};
  const v8 = process.getBuiltinModule("v8");
  return {
    held: () => v8.getHeapStatistics().used_heap_size,
    collect: () => {
      Reflect.apply(collect, globalThis, []);
    },
  };
}

/**
 * The A/B harness in a Node or Bun process: the bench application's client over a store this
 * build opens on the addon at `addon`, as an application opens one.
 */
export class NodeAb {
  private constructor(
    readonly host: Host,
    readonly cases: readonly Case<Host>[],
    private readonly client: ProcessClient,
    private readonly dir: string,
  ) {}

  static async open(name: string, addon: string, dir: string, items: number): Promise<NodeAb> {
    await mkdir(dir, { recursive: true });
    const path = join(dir, "ab.db");
    const artifact = Artifact.open({
      platform: process.platform,
      arch: process.arch,
      explicit: addon,
      require,
      trace: () => undefined,
    });
    let store: StoreBinding | undefined;
    const client = new ProcessClient({
      localModules,
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      store: {
        manifest: embeddedManifest,
        modules,
        schema: embeddedSchema.runtimeStoreSchema,
        delete: async () => undefined,
        open: async () =>
          (store = new Store(
            await NativeStore.open(
              artifact.module.Store,
              new NodeTransfer(),
              new WsDialer(),
              path,
              path,
              EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
            ),
          )),
      },
    });
    await client.open();
    if (store === undefined) throw new Error("the client opened no store");
    const host: Host = {
      name,
      calls: {
        mutation: (call, args) => client.mutation(makeFunctionReference<"mutation">(call), args),
        query: (call, args) => client.query(makeFunctionReference<"query">(call), args),
      },
      store,
      schema: tables(embeddedSchema.runtimeStoreSchema),
      meter: { now: () => performance.now(), ...heap() },
      items,
    };
    return new NodeAb(host, CASES, client, dir);
  }

  /**
   * Each case `theirs`, another revision's build of this module, holds too, as a pair of the two
   * builds' own operations: theirs as `a`, ours as `b`, so one process compares the revisions
   * operation by operation, each over a store of its own build.
   */
  against(theirs: NodeAb, counts?: { a: Crossings; b: Crossings }): Case<Host>[] {
    const named = new Map(theirs.cases.map((test) => [test.name, test]));
    return this.cases.flatMap((test) => {
      const their = named.get(test.name);
      if (their === undefined || test.local === true) return [];
      return [
        {
          name: `${test.name} [against]`,
          workload: test.workload,
          open: async (): Promise<Pair> => {
            const before = await their.open(theirs.host);
            const after = await test.open(this.host);
            return {
              a: before.a,
              b: after.a,
              // The two builds answer each operation alike, or the race says nothing of the move.
              same: (a, b) => Value.equal(a, b),
              ...(counts === undefined
                ? {}
                : { counts: { a: () => counts.a.read(), b: () => counts.b.read() } }),
              close: async () => {
                await before.close?.();
                await after.close?.();
              },
            };
          },
        },
      ];
    });
  }

  async close(): Promise<void> {
    await this.client.close();
    await rm(this.dir, { recursive: true, force: true });
  }
}

/**
 * `run.ts --race ab --host node|bun`: each case's pair interleaved over one store, written to
 * `EMBEDDED_AB_OUT`. With `EMBEDDED_AB_AGAINST` (another revision's build of this module and its
 * addon, `MODULE|ADDON`), each case's own operation runs on both builds instead.
 */
async function main(): Promise<void> {
  const env = process.env;
  const runtime = process.versions.bun === undefined ? "node" : "bun";
  const stores = env.EMBEDDED_AB_STORES ?? join(process.cwd(), "node_modules/.cache/ab-node");
  const only = env.EMBEDDED_AB_CASES?.split(",");
  const items = Number(env.EMBEDDED_LINEAR_ITEMS ?? 4096);
  const addon = env.CONVEX_EMBEDDED_NATIVE;
  if (addon === undefined) throw new Error("CONVEX_EMBEDDED_NATIVE names no addon");
  const [module, other] = env.EMBEDDED_AB_AGAINST?.split("|") ?? [];
  // Both builds' addons are counted from here, before either loads its store.
  const counts =
    other === undefined
      ? undefined
      : { a: Crossings.wrap(require(other)), b: Crossings.wrap(require(addon)) };
  const ours = await NodeAb.open(runtime, addon, join(stores, "ours"), items);
  const built: { NodeAb: typeof NodeAb } | undefined =
    module === undefined ? undefined : await import(module);
  const theirs =
    built === undefined || other === undefined
      ? undefined
      : await built.NodeAb.open(runtime, other, join(stores, "theirs"), items);
  const rows: Paired[] = [];
  try {
    const pairs = new Pairs(ours.host.meter, Number(env.EMBEDDED_AB_ROUNDS ?? 300));
    for (const test of theirs === undefined ? ours.cases : ours.against(theirs, counts)) {
      if (only !== undefined && !only.some((name) => test.name.startsWith(name))) continue;
      const row = await pairs.run(runtime, test, ours.host);
      rows.push(row);
      console.log(Table.line(row));
    }
  } finally {
    await theirs?.close();
    await ours.close();
  }
  if (env.EMBEDDED_AB_OUT !== undefined) {
    await mkdir(dirname(env.EMBEDDED_AB_OUT), { recursive: true });
    await writeFile(env.EMBEDDED_AB_OUT, JSON.stringify({ host: runtime, rows }, null, 2));
  }
  const failed = rows.filter((row) => row.error !== undefined);
  if (failed.length > 0)
    throw new Error(`A/B cases failed: ${failed.map((row) => row.case).join(", ")}`);
}

if (import.meta.main) await main();
