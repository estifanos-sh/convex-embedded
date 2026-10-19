/**
 * The Linear dataset on the log-structured engine (`crates/lsm`) over a pool of OPFS sync access
 * handles, provisioned as the browser store provisions it (48 files, a 4 MiB backlog, an 8 MiB
 * cache): a hand-written layout of JSON rows and no SQL. Rows are keyed by table and creation
 * order, so a hydration is one ordered scan and a row's position is its id; each index is a set of
 * keys the workloads scan by prefix, its sort fields encoded exactly. A strict store syncs the log
 * in every commit; maintenance runs as the store's hosts run it, one step after each commit and
 * idle steps while no request waits.
 */
import type { Batch, Dataset, Issue } from "../data";
import type { IoCount, Memory } from "../probe";

interface SyncHandle {
  read(buffer: Uint8Array, options: { at: number }): number;
  write(buffer: Uint8Array, options: { at: number }): number;
  flush(): void;
  getSize(): number;
  truncate(size: number): void;
  close(): void;
}

interface Exports {
  memory: WebAssembly.Memory;
  lsm_alloc(length: number): number;
  lsm_free(pointer: number, length: number): void;
  lsm_result(): number;
  lsm_result_length(): number;
  lsm_open(slots: number, backlog: number, cache: number): number;
  lsm_commit(pointer: number, length: number, durable: number): number;
  lsm_read(pointer: number, length: number): number;
  lsm_scan(
    lower: number,
    lowerLength: number,
    upper: number,
    upperLength: number,
    descending: number,
    limit: number,
  ): number;
  lsm_flush(): number;
  lsm_step(idle: number): number;
  lsm_close(): number;
}

/** The browser store's pool, backlog and block cache (`crates/storage/src/driver.rs`). */
const SLOTS = 48;
const BACKLOG = 4 * 1024 * 1024;
const CACHE = 8 * 1024 * 1024;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** Keys that sort as their parts do: fixed-width numbers, and text that never holds `/`. */
function sequence(position: number): string {
  return position.toString(36).padStart(8, "0");
}

/** A non-negative double as text that sorts as the number does: its IEEE bits, big-endian. */
const bits = new DataView(new ArrayBuffer(8));
const HEX = Array.from({ length: 256 }, (_, byte) => byte.toString(16).padStart(2, "0"));

function ordered(value: number): string {
  if (!(value >= 0)) throw new Error(`cannot order ${value}`);
  bits.setFloat64(0, value);
  let text = "";
  for (let at = 0; at < 8; at += 1) text += HEX[bits.getUint8(at)]!;
  return text;
}

/**
 * One commit's operations, encoded as they are staged straight into a buffer in the module's
 * memory (`[kind u8][key length u32][key]`, then `[value length u32][value]` for a write) and
 * committed from there: no array per field and no copy of the batch.
 */
class Payload {
  private pointer = 0;
  private capacity = 0;
  private used = 0;
  /** Views of the module's memory, made again only once growing it replaced its buffer. */
  private buffer: ArrayBuffer | undefined;
  private bytes = new Uint8Array(0);
  private view = new DataView(new ArrayBuffer(0));

  constructor(private readonly exports: Exports) {}

  write(key: string, value: string): void {
    this.reserve(1 + 8 + 3 * (key.length + value.length));
    this.bytes[this.pointer + this.used] = 1;
    this.used += 1;
    this.key(key);
    this.field(value);
  }

  delete(key: string): void {
    this.reserve(1 + 4 + 3 * key.length);
    this.bytes[this.pointer + this.used] = 2;
    this.used += 1;
    this.key(key);
  }

  /** A key, which the layout builds from ASCII alone, copied a unit a byte: shorter than a call. */
  private key(text: string): void {
    const at = this.pointer + this.used;
    const bytes = this.bytes;
    for (let index = 0; index < text.length; index += 1) {
      const unit = text.charCodeAt(index);
      if (unit > 0x7f) return this.field(text);
      bytes[at + 4 + index] = unit;
    }
    this.view.setUint32(at, text.length, true);
    this.used += 4 + text.length;
  }

  /** `text` as UTF-8 past the staged operations, staging nothing: its pointer and length. */
  place(text: string): [number, number] {
    this.reserve(3 * text.length);
    const at = this.pointer + this.used;
    const { written } = encoder.encodeInto(text, this.bytes.subarray(at, at + 3 * text.length));
    return [at, written];
  }

  /** Commits the staged operations and starts the next batch empty: answers the engine's code. */
  commit(durable: boolean): number {
    const used = this.used;
    this.used = 0;
    return this.exports.lsm_commit(this.pointer, used, durable ? 1 : 0);
  }

  /** `[length u32][UTF-8]`: at most three bytes a UTF-16 unit, which `reserve` holds room for. */
  private field(text: string): void {
    const at = this.pointer + this.used;
    const written =
      text.length === 0
        ? 0
        : encoder.encodeInto(text, this.bytes.subarray(at + 4, at + 4 + 3 * text.length)).written;
    this.view.setUint32(at, written, true);
    this.used += 4 + written;
  }

  /** Room for `bytes` more past the staged operations, and views of the memory that holds them. */
  private reserve(bytes: number): void {
    if (this.used + bytes > this.capacity) {
      const capacity = Math.max(2 * this.capacity, this.used + bytes, 1 << 16);
      const pointer = this.exports.lsm_alloc(capacity);
      new Uint8Array(this.exports.memory.buffer).copyWithin(
        pointer,
        this.pointer,
        this.pointer + this.used,
      );
      if (this.capacity > 0) this.exports.lsm_free(this.pointer, this.capacity);
      this.pointer = pointer;
      this.capacity = capacity;
    }
    const buffer = this.exports.memory.buffer;
    if (buffer !== this.buffer) {
      this.buffer = buffer;
      this.bytes = new Uint8Array(buffer);
      this.view = new DataView(buffer);
    }
  }
}

class Store {
  private exports: Exports | undefined;
  private handles: SyncHandle[] = [];
  private count: IoCount = Store.zero();
  private durable = false;
  private idle: ReturnType<typeof setTimeout> | undefined;
  private batch: Payload | undefined;

  constructor(private readonly name: string) {}

  static zero(): IoCount {
    return {
      reads: 0,
      readBytes: 0,
      readMs: 0,
      writes: 0,
      writeBytes: 0,
      writeMs: 0,
      flushes: 0,
      flushMs: 0,
      truncates: 0,
      wasmMs: 0,
    };
  }

  async open(durable: boolean): Promise<void> {
    this.durable = durable;
    const root = await navigator.storage.getDirectory();
    this.handles = await Promise.all(
      Array.from({ length: SLOTS }, async (_, slot) => {
        const file = await root.getFileHandle(`${this.name}.pool-${slot}`, { create: true });
        return (
          file as unknown as { createSyncAccessHandle(): Promise<SyncHandle> }
        ).createSyncAccessHandle();
      }),
    );
    const started = performance.now();
    const memory = () => new Uint8Array(this.wasm().memory.buffer);
    const { instance } = await WebAssembly.instantiateStreaming(
      fetch(new URL("../../../dist/bench/bench.wasm", import.meta.url)),
      {
        env: {
          race_entropy: () => {},
          opfs_read: (handle: number, pointer: number, length: number, at: number) => {
            const begun = performance.now();
            const read = this.handles[handle]!.read(memory().subarray(pointer, pointer + length), {
              at,
            });
            this.count.reads += 1;
            this.count.readBytes += read;
            this.count.readMs += performance.now() - begun;
            return read;
          },
          opfs_write: (handle: number, pointer: number, length: number, at: number) => {
            const begun = performance.now();
            const written = this.handles[handle]!.write(
              memory().subarray(pointer, pointer + length),
              { at },
            );
            this.count.writes += 1;
            this.count.writeBytes += written;
            this.count.writeMs += performance.now() - begun;
            return written;
          },
          opfs_sync: (handle: number) => {
            const begun = performance.now();
            this.handles[handle]!.flush();
            this.count.flushes += 1;
            this.count.flushMs += performance.now() - begun;
            return 0;
          },
          opfs_size: (handle: number) => this.handles[handle]!.getSize(),
          opfs_truncate: (handle: number, size: number) => {
            this.handles[handle]!.truncate(size);
            this.count.truncates += 1;
            return 0;
          },
        },
      },
    );
    this.exports = instance.exports as unknown as Exports;
    this.count.wasmMs += performance.now() - started;
    this.check(this.wasm().lsm_open(SLOTS, BACKLOG, CACHE));
  }

  close(): void {
    clearTimeout(this.idle);
    if (this.exports !== undefined) {
      this.check(this.exports.lsm_flush());
      this.check(this.exports.lsm_close());
    }
    for (const handle of this.handles) handle.close();
    this.handles = [];
    this.exports = undefined;
    this.batch = undefined;
  }

  /** Commits each batch as one transaction, never synced: the race's fence or close syncs. */
  load(dataset: Dataset, batches: readonly Batch[]): void {
    const payload = this.payload();
    for (const { table, from, to } of batches) {
      for (let at = from; at < to; at += 1) {
        if (table === "issues") {
          this.issueKeys(payload, dataset.issues[at]!, sequence(at));
        } else if (table === "labels") {
          payload.write(`r/labels/${sequence(at)}`, JSON.stringify(dataset.labels[at]));
        } else if (table === "issueLabels") {
          const link = dataset.issueLabels[at]!;
          payload.write(`x/label/${sequence(link.label)}/${sequence(at)}`, sequence(link.issue));
          payload.write(`x/labels/${sequence(link.issue)}/${sequence(at)}`, sequence(link.label));
        } else {
          const comment = dataset.comments[at]!;
          payload.write(
            `r/comments/${sequence(comment.issue)}/${ordered(comment.createdAt)}/${sequence(at)}`,
            JSON.stringify(comment),
          );
        }
      }
      this.check(payload.commit(false));
      // A load is one request, so the step each commit's wake asks for runs behind that commit,
      // as the store's queue runs it behind the mutation that committed.
      this.check(this.wasm().lsm_step(0));
    }
  }

  private issueKeys(payload: Payload, issue: Issue, at: string): void {
    payload.write(`r/issues/${at}`, JSON.stringify(issue));
    payload.write(
      `x/team_state/${issue.team}/${issue.state}/${ordered(issue.sortOrder)}/${at}`,
      "",
    );
    payload.write(`x/assignee/${issue.assignee}/${ordered(issue.updatedAt)}/${at}`, "");
  }

  /** The issues' values in creation order, moved to the page whole. */
  hydrate(): Uint8Array {
    return this.scanBytes("r/issues/", 2 ** 31 - 1);
  }

  list(team: string, state: string, limit: number): unknown[] {
    return this.scan(`x/team_state/${team}/${state}/`, limit).map(([key]) =>
      this.row(`r/issues/${key.slice(key.lastIndexOf("/") + 1)}`),
    );
  }

  byLabel(label: number, limit: number): unknown[] {
    return this.scan(`x/label/${sequence(label)}/`, limit).map(([, issue]) =>
      this.row(`r/issues/${issue}`),
    );
  }

  get(position: number): unknown {
    return this.row(`r/issues/${sequence(position)}`);
  }

  detail(position: number): unknown {
    const at = sequence(position);
    return {
      issue: this.row(`r/issues/${at}`),
      labels: this.scan(`x/labels/${at}/`, 1_000).map(([, label]) => this.row(`r/labels/${label}`)),
      comments: this.scan(`r/comments/${at}/`, 1_000).map(([, value]) => JSON.parse(value)),
    };
  }

  assigned(assignee: string, limit: number): unknown[] {
    return this.scan(`x/assignee/${assignee}/`, limit).map(([key]) =>
      this.row(`r/issues/${key.slice(key.lastIndexOf("/") + 1)}`),
    );
  }

  update(position: number, priority: number, updatedAt: number): void {
    const at = sequence(position);
    const issue = this.row(`r/issues/${at}`) as Issue;
    const next = { ...issue, priority, updatedAt };
    const payload = this.payload();
    payload.delete(`x/assignee/${issue.assignee}/${ordered(issue.updatedAt)}/${at}`);
    payload.write(`r/issues/${at}`, JSON.stringify(next));
    payload.write(`x/assignee/${issue.assignee}/${ordered(updatedAt)}/${at}`, "");
    this.check(payload.commit(this.durable));
  }

  /** Syncs the log: every commit before it is durable. */
  fence(): void {
    this.check(this.wasm().lsm_flush());
  }

  /** The step a commit's wake asks for, then idle steps, each its own task, while no request waits. */
  maintain(): void {
    clearTimeout(this.idle);
    this.check(this.wasm().lsm_step(0));
    const idle = () => {
      if (this.exports === undefined) return;
      const stepped = this.wasm().lsm_step(1);
      this.check(stepped);
      if (stepped === 1) this.idle = setTimeout(idle, 0);
    };
    this.idle = setTimeout(idle, 0);
  }

  io(): IoCount {
    const count = this.count;
    this.count = Store.zero();
    return count;
  }

  memory(): Memory {
    return { wasmBytes: this.wasm().memory.buffer.byteLength };
  }

  private row(key: string): unknown {
    return JSON.parse(this.text(key));
  }

  private text(key: string): string {
    const [pointer, length] = this.payload().place(key);
    const answered = this.wasm().lsm_read(pointer, length);
    if (answered === 1) throw new Error(`engine holds no ${key}`);
    this.check(answered);
    return decoder.decode(this.result());
  }

  private scan(prefix: string, limit: number): [string, string][] {
    const bytes = this.scanBytes(prefix, limit, true);
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const out: [string, string][] = [];
    for (let at = 0; at < bytes.length;) {
      const keyLength = view.getUint32(at, true);
      const key = decoder.decode(bytes.subarray(at + 4, at + 4 + keyLength));
      at += 4 + keyLength;
      const valueLength = view.getUint32(at, true);
      out.push([key, decoder.decode(bytes.subarray(at + 4, at + 4 + valueLength))]);
      at += 4 + valueLength;
    }
    return out;
  }

  /** The scan's encoded result, copied out of WASM memory; values only unless `keys`. */
  private scanBytes(prefix: string, limit: number, keys = false): Uint8Array {
    const exports = this.wasm();
    const lower = encoder.encode(prefix);
    const upper = encoder.encode(`${prefix.slice(0, -1)}0`);
    const length = lower.length + upper.length;
    const pointer = exports.lsm_alloc(length);
    new Uint8Array(exports.memory.buffer).set(lower, pointer);
    new Uint8Array(exports.memory.buffer).set(upper, pointer + lower.length);
    const answered = exports.lsm_scan(
      pointer,
      lower.length,
      pointer + lower.length,
      upper.length,
      0,
      limit,
    );
    exports.lsm_free(pointer, length);
    this.check(answered);
    const result = this.result();
    if (keys) return result.slice();
    const view = new DataView(result.buffer, result.byteOffset, result.byteLength);
    const values: Uint8Array[] = [];
    let total = 0;
    for (let at = 0; at < result.length;) {
      at += 4 + view.getUint32(at, true);
      const valueLength = view.getUint32(at, true);
      values.push(result.subarray(at, at + 4 + valueLength));
      total += 4 + valueLength;
      at += 4 + valueLength;
    }
    const out = new Uint8Array(total);
    let offset = 0;
    for (const value of values) {
      out.set(value, offset);
      offset += value.length;
    }
    return out;
  }

  private payload(): Payload {
    this.batch ??= new Payload(this.wasm());
    return this.batch;
  }

  private result(): Uint8Array {
    const exports = this.wasm();
    const pointer = exports.lsm_result();
    return new Uint8Array(exports.memory.buffer).subarray(
      pointer,
      pointer + exports.lsm_result_length(),
    );
  }

  private check(code: number): void {
    if (code < 0) throw new Error(`engine failed (${code}): ${decoder.decode(this.result())}`);
  }

  private wasm(): Exports {
    if (this.exports === undefined) throw new Error("engine store is not open");
    return this.exports;
  }
}

let store: Store | undefined;

self.addEventListener("message", async (event: MessageEvent) => {
  const { id, op, args } = event.data as { id: number; op: string; args: unknown[] };
  try {
    let result: unknown = null;
    if (op === "open") {
      store = new Store(args[0] as string);
      await store.open(args[1] === true);
    } else {
      const target = store;
      if (target === undefined) throw new Error("engine store is not open");
      const call = Reflect.get(target, op) as (...values: unknown[]) => unknown;
      result = call.apply(target, args);
      if (op === "close") store = undefined;
    }
    self.postMessage(
      { id, result },
      { transfer: result instanceof Uint8Array ? [result.buffer] : [] },
    );
    if (op === "update" || op === "load") store?.maintain();
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
});
