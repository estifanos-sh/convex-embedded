import { describe, expect, test } from "vitest";

import { getTimerTime } from "../../src/lib/time";
import type {
  Ack,
  ImageKey,
  Recording,
  ReopenResult,
  SyncFaultResult,
  Verdict,
  Workload,
} from "./durability-worker";

type Reply<T> = { error: string; ok: false } | { ok: true; result: T };

const REQUEST_TIMEOUT_MS = 60_000;

/** One worker for one request; a fresh worker per reopen keeps no state from the one before. */
async function once<T>(message: unknown): Promise<T> {
  const worker = spawn();
  try {
    return await request<T>(worker, message);
  } finally {
    worker.terminate();
  }
}

function spawn(): Worker {
  return new Worker(new URL("./durability-worker.ts", import.meta.url), { type: "module" });
}

function request<T>(worker: Worker, message: unknown): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error(`durability worker timed out on ${JSON.stringify(message)}`)),
      REQUEST_TIMEOUT_MS,
    );
    worker.onmessage = (event: MessageEvent<Reply<T>>) => {
      clearTimeout(timer);
      if (event.data.ok) resolve(event.data.result);
      else reject(new Error(event.data.error));
    };
    worker.onerror = (event) => {
      clearTimeout(timer);
      reject(new Error(event.message || "durability worker error"));
    };
    worker.postMessage(message);
  });
}

function id(label: string): string {
  return `durability-${label}-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
}

/**
 * Reopens an image in a fresh worker against the oracle, then reopens the power-cut image of that
 * recovered session's own durable commit in another.
 */
async function certify(
  storageId: string,
  acked: Ack,
  workload: Workload,
  label: string,
): Promise<Verdict> {
  const verdict = await once<Verdict>({
    op: "certify",
    storageId,
    acked,
    durability: workload.durability,
    recover: true,
  }).catch((error: unknown) => {
    throw new Error(`${label}: ${error instanceof Error ? error.message : String(error)}`);
  });
  const { after, afterAck } = verdict;
  if (after === undefined || afterAck === undefined) throw new Error(`${label}: no recovery image`);
  const again = await once<Verdict>({
    op: "certify",
    storageId: after,
    acked: afterAck,
    durability: workload.durability,
    recover: false,
  }).catch((error: unknown) => {
    throw new Error(
      `${label} after recovery: ${error instanceof Error ? error.message : String(error)}`,
    );
  });
  expect(again.rows, `${label}: the post-recovery commit did not survive a power cut`).toBe(
    afterAck.key,
  );
  await once({ op: "delete", storageIds: [storageId, after] });
  return verdict;
}

/** The crash workloads, by the names the native sweep (`crates/storage/tests/durability/crash.rs`) runs. */
const workloads = {
  fence: { durability: "fence", commits: 16, every: 3, shape: "plain" },
  full: { durability: "full", commits: 16, every: 3, shape: "plain" },
  vacuum: { durability: "fence", commits: 18, every: 2, shape: "vacuum" },
  cancel: { durability: "fence", commits: 12, every: 2, shape: "cancel" },
  rearrange: { durability: "fence", commits: 12, every: 2, shape: "rearrange" },
  async: { durability: "fence", commits: 400, every: 7, shape: "plain" },
  refuse: { durability: "fence", commits: 9, every: 3, shape: "refuse" },
  loose: { durability: "fence", commits: 12, every: 1, shape: "loose" },
} as const satisfies Record<string, Workload>;

/** How an image was cut: a kill, a power cut, or a power cut that lost one file's writes only. */
function family(image: ImageKey): string {
  if (image.lost.length === 0) return "kill";
  if (image.lost.length > 1) return "power cut";
  return image.lost[0] === "" ? "power cut losing the database" : "power cut losing the WAL";
}

function named(name: keyof typeof workloads): Workload {
  return workloads[name];
}

async function sweep(name: "fence" | "full" | "cancel" | "loose"): Promise<Recording> {
  const workload = named(name);
  const storageId = id(name);
  const recorder = spawn();
  try {
    const recording = await request<Recording>(recorder, { op: "record", workload, storageId });
    for (const [index, image] of recording.images.entries()) {
      const imageId = `${storageId}-${index}`;
      await request(recorder, { op: "image", index, storageId: imageId });
      await certify(
        imageId,
        image.acked,
        workload,
        `${name} ${family(image)} ${image.at}/${recording.operations}`,
      );
    }
    // The oracle must be able to fail: the image before any commit, held to the last
    // acknowledgement, has lost every acknowledged transaction.
    const last = recording.images.at(-1)?.acked;
    if (last === undefined || last.key !== workload.commits) {
      throw new Error(`${name}: the workload acknowledged ${last?.key ?? 0} commits`);
    }
    const control = `${storageId}-control`;
    await request(recorder, { op: "image", index: 0, storageId: control });
    await expect(
      once({
        op: "certify",
        storageId: control,
        acked: last,
        durability: workload.durability,
        recover: false,
      }),
    ).rejects.toThrow(`acknowledged ${last.key} but recovered 0`);
    await once({ op: "delete", storageIds: [control] });
    return recording;
  } finally {
    await request(recorder, { op: "delete", storageIds: [storageId] }).catch(() => undefined);
    recorder.terminate();
  }
}

describe("OPFS crash images", () => {
  test("a fenced store survives a kill, a power cut, and a reordered power cut at every OPFS operation", async () => {
    const recording = await sweep("fence");
    expect(recording.images.length).toBeGreaterThan(0);
  }, 900_000);

  test("every FULL commit, first after open and after each checkpoint, survives a kill and a power cut at every OPFS operation", async () => {
    const recording = await sweep("full");
    expect(recording.checkpoints.completed).toBe(
      Math.floor(workloads.full.commits / workloads.full.every),
    );
  }, 900_000);

  test("a store whose checkpoints are cancelled survives a kill and a power cut at every OPFS operation", async () => {
    const recording = await sweep("cancel");
    expect(recording.checkpoints.cancelled).toBe(recording.checkpoints.completed);
    expect(recording.checkpoints.cancelled).toBeGreaterThan(0);
  }, 900_000);

  test("a store whose commits reach their checkpoints unfenced survives a kill, a power cut, and a reordered power cut at every OPFS operation", async () => {
    const recording = await sweep("loose");
    expect(recording.checkpoints.completed).toBe(workloads.loose.commits);
  }, 900_000);

  test.each([
    { durability: "full", mode: "submit" },
    { durability: "full", mode: "completion" },
    { durability: "fence", mode: "submit" },
    { durability: "fence", mode: "completion" },
  ] as const)(
    "a $durability commit whose WAL flush fails at $mode ends the store instance with a typed error, and its images reopen",
    async ({ durability, mode }) => {
      const storageId = id(`sync-${durability}-${mode}`);
      const workload: Workload = { ...named("fence"), durability };
      const result = await once<SyncFaultResult>({ op: "syncFault", durability, mode, storageId });
      expect(result.trapped).toBe(false);
      expect(result.pending).toBe("EMBEDDED_COMMIT_INDETERMINATE");
      expect(result.later).toEqual([
        "EMBEDDED_STORE_ENDED",
        "EMBEDDED_STORE_ENDED",
        "EMBEDDED_STORE_ENDED",
      ]);
      expect(result.closed).not.toBe("hang");
      const label = `${durability} ${mode} sync failure`;
      await certify(result.images.kill, result.failed, workload, `${label} kill`);
      await certify(result.images.power, result.failed, workload, `${label} power cut`);
      await once({ op: "delete", storageIds: [storageId] });
    },
    120_000,
  );

  test.each(["submit", "completion"] as const)(
    "a WAL fence that fails at %s reopens the runtime, keeps what was acknowledged, and settles the doubtful commit exactly once",
    async (mode) => {
      const storageId = id(`reopen-${mode}`);
      const result = await once<ReopenResult>({ op: "reopen", mode, storageId });
      expect(result.pending).toBe("EMBEDDED_COMMIT_INDETERMINATE");
      expect(result.next).not.toBe("hang");
      expect(["ok", "EMBEDDED_STORE_ENDED"]).toContain(result.next);
      expect(result.opens).toBe(2);
      expect(result.terminal).toBe(false);
      expect(result.acknowledged).toEqual(["crash-0001"]);
      expect(result.recovered.slice(0, 1)).toEqual(["crash-0001"]);
      expect(result.recovered.length).toBeLessThanOrEqual(2);
      expect(result.retried).toBe("ok");
      expect(result.after).toEqual(["crash-0001", "crash-0002"]);
      await once({ op: "delete", storageIds: [storageId] });
    },
    120_000,
  );
});
