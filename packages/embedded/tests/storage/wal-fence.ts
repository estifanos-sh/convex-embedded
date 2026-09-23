import { expect, test } from "vitest";

import { temporaryPath } from "../testkit/runtime";
import { nativeModule, openNativeStore } from "../testkit/native";

test.skipIf(process.env.EMBEDDED_WAL_FENCE_BENCH !== "1")(
  "measure a durable WAL fence and checkpoint after one ordinary write",
  async () => {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("wal-fence-cost"));
    await store.setup({
      hash: "f".repeat(64),
      tables: [{ name: "entries", placement: "replicated", columns: [], indexes: [] }],
    });
    const fence: number[] = [];
    const checkpoint: number[] = [];
    for (let index = 0; index < 64; index += 1) {
      await store.commit({
        docWrites: [
          {
            table: "entries",
            id: `entry-${index}`,
            data: { value: index },
            cols: {},
            creationTime: index + 1,
          },
        ],
        deletes: [],
      });
      const started = performance.now();
      if (index % 2 === 0) await store.wal.fence.write();
      else await store.wal.write();
      (index % 2 === 0 ? fence : checkpoint).push(performance.now() - started);
    }
    await store.close();
    const percentile = (values: number[], fraction: number) =>
      [...values].sort((left, right) => left - right)[Math.floor((values.length - 1) * fraction)];
    console.info({
      fenceP50Ms: percentile(fence, 0.5),
      fenceP95Ms: percentile(fence, 0.95),
      checkpointP50Ms: percentile(checkpoint, 0.5),
      checkpointP95Ms: percentile(checkpoint, 0.95),
    });
    expect(fence).toHaveLength(32);
    expect(checkpoint).toHaveLength(32);
  },
);
