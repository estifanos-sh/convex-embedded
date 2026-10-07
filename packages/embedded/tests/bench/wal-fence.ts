import { expect, test } from "vitest";

import { temporaryPath } from "../testkit/runtime";
import { nativeModule, openNativeStore } from "../testkit/native";
import { drain } from "../testkit/drain";

test("measure a durable WAL fence and a maintenance drain after one ordinary write", async () => {
  const store = await openNativeStore(nativeModule().Store, temporaryPath("wal-fence-cost"));
  await store.setup({
    hash: "f".repeat(64),
    tables: [{ name: "entries", placement: "replicated", columns: [], indexes: [] }],
  });
  const fence: number[] = [];
  const drained: number[] = [];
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
    else await drain(store);
    (index % 2 === 0 ? fence : drained).push(performance.now() - started);
  }
  await store.close();
  const percentile = (values: number[], fraction: number) =>
    [...values].sort((left, right) => left - right)[Math.floor((values.length - 1) * fraction)];
  console.info({
    fenceP50Ms: percentile(fence, 0.5),
    fenceP95Ms: percentile(fence, 0.95),
    drainP50Ms: percentile(drained, 0.5),
    drainP95Ms: percentile(drained, 0.95),
  });
  expect(fence).toHaveLength(32);
  expect(drained).toHaveLength(32);
});
