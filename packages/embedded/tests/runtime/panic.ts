import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test } from "vitest";

import { EmbeddedError, storageError } from "../../src/lib/error";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

/**
 * A panic inside a store job never strands its caller: the call that panicked settles
 * `EMBEDDED_INVARIANT` naming the panic, every later call on that instance `EMBEDDED_STORE_ENDED`
 * (a lane job, a sync call, its close), and the owner reopens the same path onto what was durable
 * before it. The vitest timeout is only the hang guard.
 */

const schema: StoreSchema = {
  hash: "e".repeat(64),
  tables: [{ name: "notes", placement: "replicated", columns: [{ name: "n" }], indexes: [] }],
};

type Call = "commit" | "read" | "identity" | "clock";
const CALLS: readonly Call[] = ["commit", "read", "identity", "clock"];

const id = (index: number) => `notes|${index.toString(16).padStart(32, "0")}`;

async function call(store: Store<NativeStore>, kind: Call, index: number): Promise<unknown> {
  switch (kind) {
    case "commit":
      return store.commit({
        docWrites: [
          {
            table: "notes",
            id: id(index),
            data: { n: index },
            cols: { n: index },
            creationTime: index + 1,
          },
        ],
        deletes: [],
        freshIds: [{ table: "notes", id: id(index) }],
      });
    case "read":
      return store.doc.read("notes", id(index), []);
    case "identity":
      return store.identity.read();
    case "clock":
      return store.clock.read();
  }
}

/**
 * The code a call settles with, as the runtime reads it, or `ok`; awaited, so a call that never
 * settles is the hang.
 */
async function settled(run: () => Promise<unknown>): Promise<string> {
  try {
    await run();
    return "ok";
  } catch (error) {
    const typed = storageError(error);
    return typed instanceof EmbeddedError ? typed.code : typed.message;
  }
}

const testkit = (): { testkitPanic: (path: string) => void } => {
  const module: object = nativeModule();
  if (!("testkitPanic" in module) || typeof module.testkitPanic !== "function")
    throw new TypeError("build the native artifact with testkit");
  const panic = module.testkitPanic;
  return { testkitPanic: (path) => Reflect.apply(panic, module, [path]) };
};

describe("a panic inside a store job", () => {
  test("settles its call as an invariant, ends the instance, and the path reopens", async () => {
    await hegel.testAsync(async (tc) => {
      const path = temporaryPath("panic");
      const store = await openNativeStore(nativeModule().Store, path);
      await store.setup(schema);
      const before = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const committed: number[] = [];
      for (let index = 0; index < before; index += 1) {
        const kind = tc.draw(gs.sampledFrom(CALLS));
        expect(await settled(() => call(store, kind, index))).toBe("ok");
        if (kind === "commit") committed.push(index);
      }
      await store.wal.fence.write();

      testkit().testkitPanic(path);
      const panicking = tc.draw(gs.sampledFrom(CALLS));
      let message = "";
      const code = await settled(async () => {
        try {
          await call(store, panicking, before);
        } catch (error) {
          message = error instanceof Error ? error.message : String(error);
          throw error;
        }
      });
      expect(code).toBe("EMBEDDED_INVARIANT");
      expect(message).toContain("a store job panicked");

      const after = tc.draw(gs.arrays(gs.sampledFrom(CALLS), { maxSize: 4 }));
      for (const [offset, kind] of after.entries()) {
        expect(await settled(() => call(store, kind, before + 1 + offset))).toBe(
          "EMBEDDED_STORE_ENDED",
        );
      }
      expect(await settled(() => store.close())).toBe("EMBEDDED_STORE_ENDED");

      const reopened = await openNativeStore(nativeModule().Store, path);
      try {
        await reopened.setup(schema);
        for (const index of committed) {
          expect(await reopened.doc.read("notes", id(index), [])).toMatchObject({ n: index });
        }
        await call(reopened, "commit", 64);
        expect(await reopened.doc.read("notes", id(64), [])).toMatchObject({ n: 64 });
      } finally {
        await reopened.close();
      }
    }, settings(12));
  });
});
