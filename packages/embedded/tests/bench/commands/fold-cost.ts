import { performance } from "node:perf_hooks";

import { FieldEngine } from "../../../src/component/merge/engine";
import { ClockTrie, LINEAGE, type ContextLeaf } from "../../../src/merge/clock";
import { unhex } from "../../../src/merge/identity";
import { GroupAuthor } from "../../testkit/merge/author";
import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../../../src/contract/generated";

const actor = new Uint8Array(16).fill(7);
const sizes =
  process.env.EMBEDDED_FOLD_COST_100K === "1"
    ? [1_024, 4_096, 16_384, 100_000]
    : [1_024, 4_096, 16_384];
const maxSourceEffects = Math.min(WIRE_CHECKPOINT_MAX_BYTES / 1_024, 8_191);

function frames(count: number): Uint8Array[] {
  const result: Uint8Array[] = [];
  let trie = ClockTrie.EMPTY;
  for (let index = 1; index <= count; index += 1) {
    const counter = BigInt(index);
    const groupId = new Uint8Array(24);
    groupId.set(actor);
    new DataView(groupId.buffer).setBigUint64(16, counter, false);
    const author = new GroupAuthor(
      {
        groupId,
        epoch: 0n,
        authorContextRoot: unhex(trie.root(LINEAGE, 0n).slice(3)),
        authorContext: index === 1 ? [] : [{ actor, counter: counter - 1n, height: counter - 1n }],
      },
      "map",
    );
    author.mapAssign(null, `key-${index}`, { kind: "string", value: "v" });
    result.push(author.finish().bytes);
    const leaf: ContextLeaf = { actor, counter, height: counter };
    trie = trie.with(leaf);
  }
  return result;
}

function measure(lengths: readonly number[], groups: number) {
  let checkpointBytes = 0;
  let checkpointGroups = 0;
  let tailBytes = 0;
  let foldReadsBytes = 0;
  let foldWritesBytes = 0;
  let foldDecodedGroups = 0;
  let dueFolds = 0;
  let maximumTail = 0;
  let firstSourceLimit: number | null = null;
  let firstWriteLimit: number | null = null;
  let largestFoldWriteBytes = 0;
  let largestFoldWriteChunks = 0;
  let lastDue: { base: number; through: number } | null = null;
  for (let index = 0; index < groups; index += 1) {
    tailBytes += lengths[index]!;
    const height = index + 1;
    if (height % 32 !== 0) continue;
    const tail = height - checkpointGroups;
    const sourceBytes = checkpointBytes + tailBytes;
    foldReadsBytes += sourceBytes;
    maximumTail = Math.max(maximumTail, tail);
    if (
      firstSourceLimit === null &&
      (sourceBytes > WIRE_CHECKPOINT_MAX_BYTES || tail > maxSourceEffects)
    ) {
      firstSourceLimit = height;
    }
    if (tail < 4 || tailBytes * tail < 2 * checkpointBytes) continue;
    lastDue = { base: checkpointGroups, through: height };
    foldDecodedGroups += height;
    dueFolds += 1;
    checkpointBytes = sourceBytes + 4 * tail;
    foldWritesBytes += checkpointBytes;
    largestFoldWriteBytes = Math.max(largestFoldWriteBytes, checkpointBytes);
    largestFoldWriteChunks = Math.max(
      largestFoldWriteChunks,
      Math.ceil(checkpointBytes / WIRE_BLOB_CHUNK_BYTES),
    );
    checkpointGroups = height;
    tailBytes = 0;
    if (firstWriteLimit === null && checkpointBytes > WIRE_CHECKPOINT_MAX_BYTES) {
      firstWriteLimit = height;
    }
  }
  return {
    groups,
    canonicalFrameBytes: lengths.slice(0, groups).reduce((sum, length) => sum + length, 0),
    dueFolds,
    foldReadsBytes,
    foldWritesBytes,
    foldDecodedGroups,
    finalCheckpointBytes: checkpointBytes,
    finalCheckpointChunks: Math.ceil(checkpointBytes / WIRE_BLOB_CHUNK_BYTES),
    maximumTail,
    firstSourceLimit,
    firstWriteLimit,
    largestFoldWriteBytes,
    largestFoldWriteChunks,
    lastDue,
    limits: {
      checkpointBytes: WIRE_CHECKPOINT_MAX_BYTES,
      chunkBytes: WIRE_BLOB_CHUNK_BYTES,
      maxSourceEffects,
    },
  };
}

function checkpoint(frames: readonly Uint8Array[]): ArrayBuffer {
  const result = new Uint8Array(frames.reduce((sum, frame) => sum + frame.byteLength + 4, 0));
  const view = new DataView(result.buffer);
  let at = 0;
  for (const frame of frames) {
    view.setUint32(at, frame.byteLength, false);
    result.set(frame, at + 4);
    at += frame.byteLength + 4;
  }
  return result.buffer;
}

function productFold(frames: readonly Uint8Array[], base: number, through: number) {
  const source = new FieldEngine(0n);
  const baseBytes = checkpoint(frames.slice(0, base));
  const started = performance.now();
  source.import(baseBytes);
  const clock = source.exportClock();
  const baseImportMs = performance.now() - started;
  const engine = new FieldEngine(0n);
  const foldStarted = performance.now();
  engine.importCheckpoint(baseBytes, clock);
  for (const frame of frames.slice(base, through)) engine.import(Uint8Array.from(frame).buffer);
  const foldImportMs = performance.now() - foldStarted;
  const snapshotStarted = performance.now();
  const result = engine.snapshot();
  const snapshotMs = performance.now() - snapshotStarted;
  if (result === null) throw new Error(`product fold at ${through} exceeded the checkpoint bound`);
  return { baseImportMs, foldImportMs, snapshotMs, actualCheckpointBytes: result.byteLength };
}

const started = performance.now();
const authored = frames(sizes.at(-1)!);
const lengths = authored.map((frame) => frame.byteLength);
for (const count of sizes) {
  const estimate = measure(lengths, count);
  const sample = estimate.lastDue;
  const actual =
    sample === null || estimate.firstSourceLimit !== null || estimate.firstWriteLimit !== null
      ? null
      : productFold(authored, sample.base, sample.through);
  if (actual !== null && actual.actualCheckpointBytes !== estimate.finalCheckpointBytes) {
    throw new Error(`fold byte model disagrees with FieldEngine at ${count}`);
  }
  console.log(
    JSON.stringify({
      ...estimate,
      productFold: actual,
    }),
  );
}
console.error(`fixtureMs=${Math.round(performance.now() - started)}`);
