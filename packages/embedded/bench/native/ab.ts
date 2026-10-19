import { makeFunctionReference } from "convex/server";
import { embeddedManifest, embeddedSchema, pack } from "virtual:convex-embedded";
import { embeddedIdentity } from "virtual:convex-embedded/identity";

import native from "../../specs/NativeConvexEmbedded";
import { MobileCrypto } from "../../src/native/crypto";
import { MobileRuntime } from "../../src/native/runtime";
import { unbase64 } from "../../src/lib/base64";
import { tables } from "../../src/runtime/tables";
import { ProcessClient } from "../../src/runtime/process";
import type { StoreBinding } from "../../src/storage/binding";
import { CASES } from "../ab/cases";
import { Pairs, type Meter } from "../ab/pairs";

/** Hermes's counters, where its runtime exposes them. */
interface Instrumented {
  getInstrumentedStats?: () => Record<string, unknown>;
}

/** The bytes Hermes has allocated since it started, or `undefined` where it does not count them. */
function allocated(): number | undefined {
  const hermes = (globalThis as { HermesInternal?: Instrumented }).HermesInternal;
  const total = hermes?.getInstrumentedStats?.().js_totalAllocatedBytes;
  return typeof total === "number" ? total : undefined;
}

/**
 * The A/B harness on the device (`diagnose.ts --ab`): every case over a store the mobile runtime
 * opens as the package's client does, each row logged under `mark` as it lands.
 */
export class DeviceAb {
  constructor(
    private readonly name: string,
    private readonly mark: string,
    private readonly items: number,
    private readonly rounds: number,
  ) {}

  async run(path: string): Promise<void> {
    const runtime = MobileRuntime.open(native);
    MobileCrypto.open(globalThis, (bytes) => runtime.random(bytes));
    let store: StoreBinding | undefined;
    const client = new ProcessClient({
      moduleGraphHash: embeddedIdentity.moduleGraphHash,
      store: {
        manifest: embeddedManifest,
        pack: unbase64(pack),
        data: runtime.icu(),
        schema: embeddedSchema.runtimeStoreSchema,
        delete: () => runtime.delete(path),
        open: async () => (store = await runtime.store(path)),
      },
    });
    await client.open();
    try {
      if (store === undefined) throw new Error("the client opened no store");
      const opened = store;
      const meter: Meter =
        allocated() === undefined
          ? { now: () => performance.now() }
          : { now: () => performance.now(), allocated: () => allocated() ?? 0 };
      const host = {
        name: this.name,
        calls: {
          mutation: (name: string, args: Record<string, unknown>) =>
            client.mutation(makeFunctionReference<"mutation">(name), args),
          query: (name: string, args: Record<string, unknown>) =>
            client.query(makeFunctionReference<"query">(name), args),
          watch: (
            name: string,
            args: Record<string, unknown>,
            onUpdate: (value: unknown) => void = () => undefined,
          ) => {
            const watch = client.watch(makeFunctionReference<"query">(name), args);
            return watch.onUpdate(() => onUpdate(watch.localQueryResult()));
          },
        },
        read: async (table: string, id: string) =>
          (await opened.doc.read(table, [id], ["doc"], false))[0]?.doc ?? null,
        schema: tables(embeddedSchema.runtimeStoreSchema),
        meter,
        items: this.items,
      };
      const pairs = new Pairs(meter, this.rounds);
      for (const test of CASES) {
        const row = await pairs.run(host.name, test, host);
        console.log(`${this.mark} ${JSON.stringify({ ab: true, ...row })}`);
        if (row.error !== undefined)
          console.log(
            `${this.mark} error ${JSON.stringify({ workload: row.case, detail: row.error })}`,
          );
      }
    } finally {
      await client.close();
      await runtime.delete(path).catch(() => undefined);
    }
  }
}
