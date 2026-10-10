/**
 * The Linear dataset on the log-structured engine (`crates/lsm`) over a pool of OPFS sync access
 * handles: a store-native layout with no SQL. Rows are keyed by table and creation order, so a
 * hydration is one ordered scan; an id resolves through one key to its row; each index is a set of
 * keys the workloads scan by prefix. Every write commits durably.
 */
import type { Dataset, Issue } from "../data";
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
  lsm_open(slots: number): number;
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
  lsm_idle(): number;
  lsm_close(): number;
}

const SLOTS = 12;
const BATCH_ROWS = 500;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** Keys that sort as their parts do: fixed-width numbers, and text that never holds `/`. */
function sequence(position: number): string {
  return position.toString(36).padStart(8, "0");
}

function ordered(value: number): string {
  return Math.round(value * 1_000)
    .toString(36)
    .padStart(12, "0");
}

class Store {
  private exports: Exports | undefined;
  private handles: SyncHandle[] = [];
  private count: IoCount = Store.zero();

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

  async open(): Promise<void> {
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
      fetch(new URL("../../../dist/lsm/lsm.wasm", import.meta.url)),
      {
        env: {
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
    this.check(this.wasm().lsm_open(SLOTS));
  }

  close(): void {
    if (this.exports !== undefined) this.check(this.exports.lsm_close());
    for (const handle of this.handles) handle.close();
    this.handles = [];
    this.exports = undefined;
  }

  load(dataset: Dataset): void {
    const issues = dataset.issues.map((_, position) => sequence(position));
    const writes: [string, string][] = [];
    const flush = (durable: boolean) => {
      this.commit(writes, durable);
      writes.length = 0;
    };
    dataset.labels.forEach((label) =>
      writes.push([`r/labels/${label.key}`, JSON.stringify(label)]),
    );
    dataset.issues.forEach((issue, position) => {
      for (const [key, value] of this.issueKeys(issue, issues[position]!))
        writes.push([key, value]);
      if (writes.length >= BATCH_ROWS * 4) flush(false);
    });
    dataset.issueLabels.forEach((link) => {
      const label = dataset.labels[link.label]!.key;
      writes.push([`x/label/${label}/${issues[link.issue]}`, ""]);
      writes.push([`x/labels/${issues[link.issue]}/${label}`, ""]);
      if (writes.length >= BATCH_ROWS * 4) flush(false);
    });
    dataset.comments.forEach((comment, position) => {
      writes.push([
        `r/comments/${issues[comment.issue]}/${sequence(position)}`,
        JSON.stringify({ ...comment, issue: dataset.issues[comment.issue]!.key }),
      ]);
      if (writes.length >= BATCH_ROWS * 4) flush(false);
    });
    flush(true);
    this.check(this.wasm().lsm_idle());
  }

  private issueKeys(issue: Issue, at: string): [string, string][] {
    return [
      [`r/issues/${at}`, JSON.stringify(issue)],
      [`i/issues/${issue.key}`, at],
      [`x/team_state/${issue.team}/${issue.state}/${ordered(issue.sortOrder)}/${at}`, ""],
      [`x/assignee/${issue.assignee}/${ordered(issue.updatedAt)}/${at}`, ""],
    ];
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

  byLabel(label: string, limit: number): unknown[] {
    return this.scan(`x/label/${label}/`, limit).map(([key]) =>
      this.row(`r/issues/${key.slice(key.lastIndexOf("/") + 1)}`),
    );
  }

  get(key: string): unknown {
    return this.row(`r/issues/${this.text(`i/issues/${key}`)}`);
  }

  detail(key: string): unknown {
    const at = this.text(`i/issues/${key}`);
    return {
      issue: this.row(`r/issues/${at}`),
      labels: this.scan(`x/labels/${at}/`, 64).map(([link]) =>
        this.row(`r/labels/${link.slice(link.lastIndexOf("/") + 1)}`),
      ),
      comments: this.scan(`r/comments/${at}/`, 1_000).map(([, value]) => JSON.parse(value)),
    };
  }

  update(key: string, priority: number, updatedAt: number): void {
    const at = this.text(`i/issues/${key}`);
    const issue = this.row(`r/issues/${at}`) as Issue;
    const next = { ...issue, priority, updatedAt };
    this.commit(
      [
        [`r/issues/${at}`, JSON.stringify(next)],
        [`x/assignee/${issue.assignee}/${ordered(updatedAt)}/${at}`, ""],
      ],
      true,
      [`x/assignee/${issue.assignee}/${ordered(issue.updatedAt)}/${at}`],
    );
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
    const exports = this.wasm();
    const answered = this.call(encoder.encode(key), (pointer, length) =>
      exports.lsm_read(pointer, length),
    );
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

  private commit(writes: [string, string][], durable: boolean, deletes: string[] = []): void {
    const parts: Uint8Array[] = [];
    let total = 0;
    const field = (bytes: Uint8Array) => {
      const size = new Uint8Array(4);
      new DataView(size.buffer).setUint32(0, bytes.length, true);
      parts.push(size, bytes);
      total += 4 + bytes.length;
    };
    for (const key of deletes) {
      parts.push(Uint8Array.of(2));
      total += 1;
      field(encoder.encode(key));
    }
    for (const [key, value] of writes) {
      parts.push(Uint8Array.of(1));
      total += 1;
      field(encoder.encode(key));
      field(encoder.encode(value));
    }
    const payload = new Uint8Array(total);
    let offset = 0;
    for (const part of parts) {
      payload.set(part, offset);
      offset += part.length;
    }
    const exports = this.wasm();
    this.check(
      this.call(payload, (pointer, length) => exports.lsm_commit(pointer, length, durable ? 1 : 0)),
    );
  }

  private call(bytes: Uint8Array, work: (pointer: number, length: number) => number): number {
    const exports = this.wasm();
    const pointer = exports.lsm_alloc(bytes.length);
    new Uint8Array(exports.memory.buffer).set(bytes, pointer);
    try {
      return work(pointer, bytes.length);
    } finally {
      exports.lsm_free(pointer, bytes.length);
    }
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
      await store.open();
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
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
});
