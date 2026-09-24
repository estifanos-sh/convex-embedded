import { expect, test } from "vitest";

import { runWorker } from "../testkit/browser/worker";

interface Result {
  authorMs: number;
  groupMs: { first: number; last: number; max: number };
  bytes: number;
  groups: number;
  initialKiB: number;
  lastGroupMs: number;
  peakKiB: number;
  readMs: number;
  refusal: { rejected: boolean; heldBytes: number; retried: boolean };
  transaction: { bodyBytes: number; title: string; ms: number };
  reopenMs: number;
  reopenedKiB: number;
  follower: { applyMs: number; bytes: number; title: string; peakKiB: number };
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

/**
 * WASM high-water above the opened store, per byte of field text. A group used to render the whole
 * field into its row, which grew the high-water by about 5 MiB per 16 KiB group and failed 1 MiB at
 * group 33; the retained cost is now the field's state for the text, linear in its length. On the
 * shared chunked engine order that state is about 70 bytes per character (natively 1.1 MiB per
 * 16 KiB group committed), up from 34 on the scalar vector it replaced.
 */
const GROWTH_PER_BYTE = 96;

test("1 MiB and bounded-group 4 MiB text author, refuse and retry, transact, reopen, and follow", async () => {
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
      await fetch(
        `/__convex_embedded_browser_log?entry=${encodeURIComponent(
          JSON.stringify({ phase: "paged-field:sample", sample, userAgent: navigator.userAgent }),
        )}`,
      );
      expect(sample.bytes).toBe(bytes);
      expect(sample.groups).toBe(bytes / (16 * 1024));
      const chunk = 16 * 1024;
      const refusedAt = Math.floor(sample.groups / 2);
      expect(sample.refusal).toEqual({
        rejected: true,
        heldBytes: refusedAt * chunk,
        retried: true,
      });
      expect(sample.transaction).toMatchObject({ bodyBytes: bytes + chunk, title: "paged field" });
      expect(sample.follower).toMatchObject({ bytes: bytes + chunk, title: "paged field" });
      expect(sample.follower.peakKiB - sample.initialKiB).toBeLessThanOrEqual(
        (GROWTH_PER_BYTE * bytes) / 1024,
      );
      expect(sample.reopenMs).toBeGreaterThan(0);
      expect(sample.reopenedKiB).toBeLessThanOrEqual(256 * 1024);
      expect(sample.peakKiB - sample.initialKiB).toBeLessThanOrEqual(
        (GROWTH_PER_BYTE * bytes) / 1024,
      );
    } finally {
      worker.terminate();
    }
  }
  console.info("paged field browser samples", JSON.stringify(samples));
  const [small, large] = samples;
  if (small === undefined || large === undefined) throw new Error("a paged field size did not run");
  expect(large.peakKiB - large.initialKiB).toBeLessThanOrEqual(
    4 * (small.peakKiB - small.initialKiB) + 16 * 1024,
  );
}, 900_000);
