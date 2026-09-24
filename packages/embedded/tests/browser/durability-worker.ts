import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker for the OPFS crash-image sweep. It records every write, truncate, and flush the
 * WASM store issues through its OPFS sync access handles while it runs a workload of
 * `protocol/storage/crash.json`, and from that log derives the image a crash would leave:
 *
 * - a kill at operation `i` keeps every write and truncate before `i` (OPFS writes land when the
 *   call returns, so a dead worker leaves exactly those);
 * - a power cut at operation `i` keeps, per file, only its bytes as of its last flush before `i`.
 *
 * The page writes each distinct image to fresh storage and reopens it here in a fresh worker.
 * Both drive the store the product ships; nothing is replayed through a second engine.
 */
import { makeFunctionReference } from "convex/server";

import { Opfs } from "../../src/browser/opfs";
import { record as decoded } from "../../src/lib/record";
import { Worker } from "../../src/browser/runtime";

const createDocument = makeFunctionReference<
  "mutation",
  { slug: string; title: string; updatedAt: number },
  { _id: string }
>("documents:write");
const listDocuments = makeFunctionReference<"query", { limit: number; prefix: string }, Document[]>(
  "documents:read",
);

interface Document {
  slug: string;
  title: string;
  updatedAt: number;
}

export interface Workload {
  durability: "fence" | "full";
  commits: number;
  every: number;
  vacuum: boolean;
  cancel: boolean;
  rearrange: boolean;
}

/** An acknowledgement: commit `key` is durable, and for FULL commits so is leader fence `fence`. */
export interface Ack {
  key: number;
  fence: number;
}

export interface ImageKey {
  at: number;
  power: boolean;
  acked: Ack;
}

export interface Recording {
  operations: number;
  images: ImageKey[];
  checkpoints: { cancelled: number; completed: number };
}

export interface Verdict {
  rows: number;
  fence: number;
  /** The storage holding the power-cut image taken after the post-recovery FULL commit. */
  after: string | undefined;
  afterAck: Ack | undefined;
}

export interface SyncFaultResult {
  acknowledged: boolean;
  error: string | undefined;
  /** What the store wrote to stderr when the failed sync aborted it. */
  panic: string | undefined;
  failed: Ack;
  images: { kill: string; power: string };
  retried: { ack: Ack; image: string } | undefined;
}

type Fault = { op: "write" | "flush"; suffix: string; mode: "submit" | "completion" };

type Request =
  | { op: "record"; workload: Workload; storageId: string }
  | { op: "image"; index: number; storageId: string }
  | {
      op: "certify";
      storageId: string;
      acked: Ack;
      durability: Workload["durability"];
      recover: boolean;
    }
  | { op: "syncFault"; durability: Workload["durability"]; mode: Fault["mode"]; storageId: string }
  | { op: "delete"; storageIds: string[] };

interface SyncHandle {
  close(): void;
  flush(): void;
  getSize(): number;
  read(buffer: Uint8Array, options: { at: number }): number;
  truncate(size: number): void;
  write(buffer: Uint8Array, options: { at: number }): number;
}

declare const FileSystemFileHandle: {
  prototype: {
    createSyncAccessHandle: (this: { name: string }, options?: unknown) => Promise<SyncHandle>;
  };
};

type Operation =
  | { kind: "write"; file: string; at: number; bytes: Uint8Array }
  | { kind: "truncate"; file: string; size: number }
  | { kind: "flush"; file: string };

const SUFFIXES = ["", "-wal", "-shm"] as const;
const NONE: Ack = { key: 0, fence: 0 };

/** Logs the mutating calls on the sync access handles of one storage path, in call order. */
class Recorder {
  readonly operations: Operation[] = [];
  readonly base = new Map<string, Uint8Array>();
  readonly acks: Array<{ at: number; ack: Ack }> = [];
  fault: Fault | undefined;
  faults = 0;
  private recording = true;

  constructor(readonly path: string) {
    const create = FileSystemFileHandle.prototype.createSyncAccessHandle;
    const wrap = (file: string, sync: SyncHandle) => {
      if (file.startsWith(path)) this.wrap(file, sync);
    };
    FileSystemFileHandle.prototype.createSyncAccessHandle = async function (options) {
      const sync = await create.call(this, options);
      wrap(this.name, sync);
      return sync;
    };
  }

  /** Ends the log: what the store does after this, such as its closing checkpoint, is no crash. */
  stop(): void {
    this.recording = false;
  }

  private log(operation: Operation): void {
    if (this.recording) this.operations.push(operation);
  }

  ack(ack: Ack): void {
    this.acks.push({ at: this.operations.length, ack });
  }

  private wrap(file: string, sync: SyncHandle): void {
    const initial = new Uint8Array(sync.getSize());
    sync.read(initial, { at: 0 });
    this.base.set(file, initial);
    const write = sync.write.bind(sync);
    const truncate = sync.truncate.bind(sync);
    const flush = sync.flush.bind(sync);
    sync.write = (buffer, options) => {
      const fault = this.take("write", file);
      if (fault === "submit") throw new DOMException("injected write failure", "UnknownError");
      const written = write(buffer, options);
      this.log({
        kind: "write",
        file,
        at: options.at,
        bytes: buffer.slice(0, Math.max(0, written)),
      });
      if (fault === "completion") throw new DOMException("injected write failure", "UnknownError");
      return written;
    };
    sync.truncate = (size) => {
      truncate(size);
      this.log({ kind: "truncate", file, size });
    };
    sync.flush = () => {
      const fault = this.take("flush", file);
      if (fault === "submit") throw new DOMException("injected flush failure", "UnknownError");
      flush();
      this.log({ kind: "flush", file });
      if (fault === "completion") throw new DOMException("injected flush failure", "UnknownError");
    };
  }

  private take(op: Fault["op"], file: string): Fault["mode"] | undefined {
    const fault = this.fault;
    if (fault === undefined || fault.op !== op || file !== `${this.path}${fault.suffix}`) {
      return undefined;
    }
    this.fault = undefined;
    this.faults += 1;
    return fault.mode;
  }

  /** The acknowledgement in force at a kill before operation `at`. */
  acked(at: number): Ack {
    let acked = NONE;
    for (const entry of this.acks) if (entry.at <= at) acked = entry.ack;
    return acked;
  }

  /**
   * One kill point per operation and one after the last. Kill points that leave the same bytes
   * share one image, certified against the latest acknowledgement among them.
   */
  keys(): ImageKey[] {
    const keys = new Map<string, ImageKey>();
    let mutations = 0;
    const flushed = new Map<string, number>();
    for (let at = 0; at <= this.operations.length; at += 1) {
      const acked = this.acked(at);
      keys.set(`process:${mutations}`, { at, power: false, acked });
      keys.set(`power:${[...flushed].join(",")}`, { at, power: true, acked });
      const operation = this.operations[at];
      if (operation === undefined) break;
      if (operation.kind === "flush") flushed.set(operation.file, at);
      else mutations += 1;
    }
    return [...keys.values()].sort((a, b) => a.at - b.at || Number(a.power) - Number(b.power));
  }

  replay(): Replay {
    return new Replay(this);
  }
}

/** Walks the log forward once, holding each file's live bytes and its bytes as of its last flush. */
class Replay {
  private next = 0;
  private readonly live = new Map<string, Uint8Array>();
  private readonly durable = new Map<string, Uint8Array>();

  constructor(private readonly recorder: Recorder) {
    for (const [file, bytes] of recorder.base) {
      this.live.set(file, bytes.slice());
      this.durable.set(file, bytes.slice());
    }
  }

  get position(): number {
    return this.next;
  }

  image(at: number, power: boolean): Map<string, Uint8Array> {
    if (at < this.next) throw new Error(`replay is past ${at}`);
    for (; this.next < at; this.next += 1) {
      const operation = this.recorder.operations[this.next];
      if (operation === undefined) break;
      const bytes = this.live.get(operation.file) ?? new Uint8Array();
      if (operation.kind === "flush") {
        this.durable.set(operation.file, bytes.slice());
      } else if (operation.kind === "truncate") {
        this.live.set(operation.file, resized(bytes, operation.size));
      } else {
        const end = operation.at + operation.bytes.length;
        const grown = end > bytes.length ? resized(bytes, end) : bytes;
        grown.set(operation.bytes, operation.at);
        this.live.set(operation.file, grown);
      }
    }
    return power ? this.durable : this.live;
  }
}

function resized(bytes: Uint8Array, size: number): Uint8Array {
  const next = new Uint8Array(size);
  next.set(bytes.subarray(0, Math.min(size, bytes.length)));
  return next;
}

let recorder: Recorder | undefined;
let replay: Replay | undefined;
let images: ImageKey[] = [];

self.onmessage = (event: MessageEvent<Request>) => {
  const request = event.data;
  replyToWorkerRequest(
    request.op === "record"
      ? record(request.workload, request.storageId)
      : request.op === "image"
        ? image(request.index, request.storageId)
        : request.op === "certify"
          ? certify(request.storageId, request.acked, request.durability, request.recover)
          : request.op === "syncFault"
            ? syncFault(request.durability, request.mode, request.storageId)
            : remove(request.storageIds),
  );
};

function storagePath(storageId: string): string {
  return `convex-embedded-${storageId}.db`;
}

async function open(storageId: string): Promise<Worker> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  return await Worker.open({ modules, storagePath: storagePath(storageId), storeSchema, wasm });
}

/** The documents a crash image holds, in slug order, each decoded or refused as torn. */
async function documents(state: Worker): Promise<Document[]> {
  const rows = await state.runner.query(listDocuments, { limit: 64, prefix: "crash-" });
  if (!Array.isArray(rows)) throw new Error("document query did not return an array");
  return rows.map((row: unknown) => {
    const document = decoded(row);
    const { slug, title, updatedAt } = document ?? {};
    if (typeof slug !== "string" || typeof title !== "string" || typeof updatedAt !== "number") {
      throw new Error(`a document is torn: ${JSON.stringify(row)}`);
    }
    return { slug, title, updatedAt };
  });
}

function fields(key: number): { slug: string; title: string; updatedAt: number } {
  return {
    slug: `crash-${String(key).padStart(4, "0")}`,
    title: "x".repeat(300 + ((key * 211) % 2_600)),
    updatedAt: key,
  };
}

/** One acknowledged transaction: a NORMAL commit made durable by the workload's durability. */
async function commit(state: Worker, key: number, durability: Workload["durability"]) {
  await state.runner.mutation(createDocument, fields(key));
  if (durability === "full") return { key, fence: Number(await state.store.leader.fence.write()) };
  await state.store.wal.fence.write();
  return { key, fence: 0 };
}

async function record(workload: Workload, storageId: string): Promise<Recording> {
  const path = storagePath(storageId);
  recorder = new Recorder(path);
  const state = await open(storageId);
  const checkpoints = { cancelled: 0, completed: 0 };
  try {
    for (let key = 1; key <= workload.commits; key += 1) {
      recorder.ack(await commit(state, key, workload.durability));
      if (key % workload.every !== 0) continue;
      if (workload.cancel) {
        // The OPFS form of a cancelled `PRAGMA wal_checkpoint`: its first database write lands
        // and then reports failure, so the statement unwinds mid-backfill and is run again.
        recorder.fault = { op: "write", suffix: "", mode: "completion" };
        const cancelled = await state.store.wal.write().then(
          () => false,
          () => true,
        );
        if (!cancelled || recorder.fault !== undefined) {
          throw new Error(`checkpoint at ${key} was not cancelled`);
        }
        checkpoints.cancelled += 1;
      }
      await state.store.wal.write();
      checkpoints.completed += 1;
    }
  } finally {
    recorder.stop();
    await state.close().catch(() => undefined);
  }
  images = recorder.keys();
  replay = recorder.replay();
  return { operations: recorder.operations.length, images, checkpoints };
}

async function image(index: number, storageId: string): Promise<void> {
  const key = images[index];
  if (recorder === undefined || replay === undefined || key === undefined) {
    throw new Error(`no recorded image ${index}`);
  }
  if (replay.position > key.at) replay = recorder.replay();
  await materialize(recorder, replay.image(key.at, key.power), storageId);
}

async function materialize(
  from: Recorder,
  files: Map<string, Uint8Array>,
  storageId: string,
): Promise<void> {
  const target = storagePath(storageId);
  const opfs = new Opfs();
  try {
    for (const suffix of SUFFIXES) {
      const sync = await opfs.open(`${target}${suffix}`);
      const bytes = files.get(`${from.path}${suffix}`) ?? new Uint8Array();
      sync.truncate(0);
      sync.write(bytes, { at: 0 });
      sync.flush();
    }
  } finally {
    opfs.close();
  }
}

/**
 * Reopens an image and holds it to the native sweep's oracle: every acknowledged transaction is
 * present, the documents form one gapless prefix, and none is torn. Then it makes one more
 * transaction durable — the first FULL commit after crash recovery, for a FULL workload — and
 * leaves the power-cut image of that session for the page to reopen in turn.
 */
async function certify(
  storageId: string,
  acked: Ack,
  durability: Workload["durability"],
  recover: boolean,
): Promise<Verdict> {
  const path = storagePath(storageId);
  const session = new Recorder(path);
  const state = await open(storageId);
  let verdict: Verdict;
  try {
    const held = await documents(state);
    const rows = held.length;
    held.forEach((document, index) => {
      const expected = fields(index + 1);
      if (
        document.slug !== expected.slug ||
        document.title !== expected.title ||
        document.updatedAt !== expected.updatedAt
      ) {
        throw new Error(`document ${index + 1} of ${rows} is missing or torn: ${document.slug}`);
      }
    });
    if (rows < acked.key) throw new Error(`acknowledged ${acked.key} but recovered ${rows}`);
    if (!recover) return { rows, fence: 0, after: undefined, afterAck: undefined };
    const after = await commit(state, rows + 1, durability);
    if (durability === "full" && after.fence <= acked.fence) {
      throw new Error(
        `acknowledged fence ${acked.fence} but the next FULL commit wrote ${after.fence}`,
      );
    }
    session.ack(after);
    const afterId = `${storageId}-after`;
    await materialize(session, session.replay().image(session.operations.length, true), afterId);
    verdict = { rows, fence: after.fence - 1, after: afterId, afterAck: after };
  } finally {
    await state.close().catch(() => undefined);
  }
  return verdict;
}

/**
 * A durability commit whose WAL flush fails — before the flush reaches storage (`submit`) or
 * after it did (`completion`) — must reject. The kill and power-cut images taken at that moment
 * must still hold everything acknowledged before it. With `data_sync_retry` off, as the store
 * runs, a failed FULL commit sync aborts the store instance, so its next commit is the first after
 * crash recovery; a failed WAL fence leaves the instance serving, and its retry must be durable.
 */
async function syncFault(
  durability: Workload["durability"],
  mode: Fault["mode"],
  storageId: string,
): Promise<SyncFaultResult> {
  const path = storagePath(storageId);
  const session = new Recorder(path);
  const state = await open(storageId);
  let panic: string | undefined;
  try {
    const first = await commit(state, 1, durability);
    session.ack(first);
    session.fault = { op: "flush", suffix: "-wal", mode };
    let acknowledged = false;
    let error: string | undefined;
    try {
      await commit(state, 2, durability);
      acknowledged = true;
    } catch (failure) {
      error = failure instanceof Error ? failure.message : String(failure);
    }
    if (session.faults !== 1) throw new Error("the WAL flush fault never fired");
    const stderr = state.wasm?.stderr ?? "";
    panic = stderr.includes("panicked") ? stderr.trim() : undefined;
    const replay = session.replay();
    const at = session.operations.length;
    const images = { kill: `${storageId}-kill`, power: `${storageId}-power` };
    await materialize(session, replay.image(at, false), images.kill);
    await materialize(session, replay.image(at, true), images.power);
    let retried: SyncFaultResult["retried"];
    if (panic === undefined) {
      const held = await documents(state);
      let fence = 0;
      if (durability === "full") fence = Number(await state.store.leader.fence.write());
      else await state.store.wal.fence.write();
      const ack = { key: held.length, fence };
      session.ack(ack);
      const image = `${storageId}-retried`;
      await materialize(session, replay.image(session.operations.length, true), image);
      retried = { ack, image };
    }
    return { acknowledged, error, panic, failed: first, images, retried };
  } finally {
    // An aborted instance never answers again; the page terminates this worker instead.
    if (panic === undefined) await state.close().catch(() => undefined);
  }
}

async function remove(storageIds: string[]): Promise<void> {
  const opfs = new Opfs();
  for (const storageId of storageIds) await opfs.delete(storagePath(storageId));
}
