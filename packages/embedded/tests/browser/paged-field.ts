import { expect, test } from "vitest";

import { runWorker } from "../testkit/browser/worker";

interface Result {
  authorMs: number;
  bytes: number;
  groups: number;
  initialKiB: number;
  lastGroupMs: number;
  peakKiB: number;
  readMs: number;
  reopenMs: number;
  reopenedKiB: number;
}

interface Progress {
  phase: string;
  group: number;
  elapsedMs: number;
  peakKiB: number;
  lastGroupMs: number;
  beforeAuthorKiB: number;
  beforeApplyKiB: number;
  afterApplyKiB: number;
}

test("1 MiB and bounded-group 4 MiB text survive a fresh OPFS reopen", async () => {
  const samples: Result[] = [];
  for (const bytes of [1024 * 1024, 4 * 1024 * 1024]) {
    const worker = new Worker(new URL("./paged-field-worker.ts", import.meta.url), {
      type: "module",
    });
    try {
      const sample = await runWorker<Result, Progress>(
        worker,
        { bytes, storageId: `paged-field-${bytes}-${crypto.randomUUID()}` },
        480_000,
        `${bytes}-byte paged field timed out`,
        `${bytes}-byte paged field worker failed`,
        (progress) => {
          if (progress.group % 8 === 0 || progress.phase !== "author")
            console.info("paged field progress", JSON.stringify({ bytes, ...progress }));
        },
      );
      samples.push(sample);
      expect(sample.bytes).toBe(bytes);
      expect(sample.groups).toBe(bytes / (16 * 1024));
      expect(sample.reopenMs).toBeGreaterThan(0);
      expect(sample.reopenedKiB).toBeLessThanOrEqual(256 * 1024);
    } finally {
      worker.terminate();
    }
  }
  console.info("paged field browser samples", JSON.stringify(samples));
  expect(samples[1]!.peakKiB - samples[1]!.initialKiB).toBeLessThanOrEqual(
    6 * (samples[0]!.peakKiB - samples[0]!.initialKiB) + 16 * 1024,
  );
}, 900_000);
