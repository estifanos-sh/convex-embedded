/**
 * The hand-coded workload oracle: a store written for exactly these workloads, with its whole index
 * in memory. Each table is one file of length-prefixed JSON rows written sequentially; the index
 * (row offsets and the postings the workloads follow) is one JSON file read whole at open and
 * written at a fence or close. Reads are one positioned read per row; a write appends the row at
 * the file's end. Nothing here is general; it bounds what moving the bytes costs.
 */
import type { Dataset } from "../data";
import type { IoCount } from "../probe";

interface SyncHandle {
  read(buffer: Uint8Array, options: { at: number }): number;
  write(buffer: Uint8Array, options: { at: number }): number;
  flush(): void;
  getSize(): number;
  truncate(size: number): void;
  close(): void;
}

interface Index {
  offsets: Record<Table, number[]>;
  lists: Record<string, number[]>;
  /** Each assignee's issues by `updatedAt`, then position. */
  assigned: Record<string, number[]>;
  updatedAt: number[];
  byLabel: number[][];
  labelsOf: number[][];
  commentsOf: number[][];
}

type Table = "issues" | "labels" | "comments";
const TABLES: readonly Table[] = ["issues", "labels", "comments"];
const CHUNK = 1 << 20;

class Floor {
  private handles = new Map<string, SyncHandle>();
  private index: Index | undefined;
  private count: IoCount = Floor.zero();
  private readonly encoder = new TextEncoder();
  private readonly decoder = new TextDecoder();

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
    for (const file of [...TABLES, "index"]) {
      const handle = await root.getFileHandle(`${this.name}.${file}`, { create: true });
      this.handles.set(
        file,
        await (
          handle as unknown as { createSyncAccessHandle(): Promise<SyncHandle> }
        ).createSyncAccessHandle(),
      );
    }
    const index = this.file("index");
    const size = index.getSize();
    if (size > 0) {
      const bytes = new Uint8Array(size);
      this.read(index, bytes, 0);
      this.index = JSON.parse(this.decoder.decode(bytes)) as Index;
    } else {
      this.index = {
        offsets: { issues: [], labels: [], comments: [] },
        lists: {},
        assigned: {},
        updatedAt: [],
        byLabel: [],
        labelsOf: [],
        commentsOf: [],
      };
    }
  }

  close(): void {
    if (this.index !== undefined) this.fence();
    for (const handle of this.handles.values()) handle.close();
    this.handles.clear();
    this.index = undefined;
  }

  load(dataset: Dataset): void {
    const offsets = { issues: [], labels: [], comments: [] } as Record<Table, number[]>;
    const rows: Record<Table, readonly unknown[]> = {
      issues: dataset.issues,
      labels: dataset.labels,
      comments: dataset.comments,
    };
    for (const table of TABLES) {
      const handle = this.file(table);
      handle.truncate(0);
      let at = 0;
      let buffer = new Uint8Array(CHUNK);
      let used = 0;
      for (const row of rows[table]) {
        const bytes = this.encoder.encode(JSON.stringify(row));
        const need = 4 + bytes.length;
        if (used + need > buffer.length) {
          this.write(handle, buffer.subarray(0, used), at);
          at += used;
          used = 0;
          if (need > buffer.length) buffer = new Uint8Array(need);
        }
        offsets[table].push(at + used);
        new DataView(buffer.buffer).setUint32(used, bytes.length, true);
        buffer.set(bytes, used + 4);
        used += need;
      }
      this.write(handle, buffer.subarray(0, used), at);
      this.flush(handle);
    }
    const lists: Record<string, number[]> = {};
    dataset.issues.forEach((issue, position) => {
      (lists[`${issue.team}|${issue.state}`] ??= []).push(position);
    });
    for (const positions of Object.values(lists)) {
      positions.sort((a, b) => dataset.issues[a]!.sortOrder - dataset.issues[b]!.sortOrder);
    }
    const byLabel: number[][] = dataset.labels.map(() => []);
    const labelsOf: number[][] = dataset.issues.map(() => []);
    const commentsOf: number[][] = dataset.issues.map(() => []);
    for (const link of dataset.issueLabels) {
      byLabel[link.label]!.push(link.issue);
      labelsOf[link.issue]!.push(link.label);
    }
    dataset.comments.forEach((comment, position) => commentsOf[comment.issue]!.push(position));
    const assigned: Record<string, number[]> = {};
    dataset.issues.forEach((issue, position) => (assigned[issue.assignee] ??= []).push(position));
    const updatedAt = dataset.issues.map((issue) => issue.updatedAt);
    for (const positions of Object.values(assigned)) {
      positions.sort((a, b) => updatedAt[a]! - updatedAt[b]! || a - b);
    }
    this.index = { offsets, lists, assigned, updatedAt, byLabel, labelsOf, commentsOf };
    this.fence();
  }

  /** Writes the index and syncs every file. */
  fence(): void {
    const index = this.file("index");
    const bytes = this.encoder.encode(JSON.stringify(this.indexed()));
    index.truncate(0);
    this.write(index, bytes, 0);
    for (const handle of this.handles.values()) this.flush(handle);
  }

  /** The issues file whole, moved to the page, which decodes every row. */
  hydrate(): Uint8Array {
    const handle = this.file("issues");
    const bytes = new Uint8Array(handle.getSize());
    this.read(handle, bytes, 0);
    return bytes;
  }

  list(team: string, state: string, limit: number): unknown[] {
    return (this.indexed().lists[`${team}|${state}`] ?? [])
      .slice(0, limit)
      .map((position) => this.row("issues", position));
  }

  byLabel(label: number, limit: number): unknown[] {
    return this.indexed()
      .byLabel[label]!.slice(0, limit)
      .map((position) => this.row("issues", position));
  }

  get(position: number): unknown {
    return this.row("issues", position);
  }

  detail(position: number): unknown {
    const index = this.indexed();
    return {
      issue: this.row("issues", position),
      labels: index.labelsOf[position]!.map((label) => this.row("labels", label)),
      comments: index.commentsOf[position]!.map((comment) => this.row("comments", comment)),
    };
  }

  assigned(assignee: string, limit: number): unknown[] {
    return (this.indexed().assigned[assignee] ?? [])
      .slice(0, limit)
      .map((position) => this.row("issues", position));
  }

  update(position: number, priority: number, updatedAt: number): void {
    const issue = this.row("issues", position) as { assignee: string };
    const row = { ...issue, priority, updatedAt };
    const bytes = this.encoder.encode(JSON.stringify(row));
    const framed = new Uint8Array(4 + bytes.length);
    new DataView(framed.buffer).setUint32(0, bytes.length, true);
    framed.set(bytes, 4);
    const handle = this.file("issues");
    const at = handle.getSize();
    this.write(handle, framed, at);
    const index = this.indexed();
    index.offsets.issues[position] = at;
    index.updatedAt[position] = updatedAt;
    const list = index.assigned[issue.assignee]!;
    list.splice(list.indexOf(position), 1);
    let place = list.length;
    while (place > 0 && index.updatedAt[list[place - 1]!]! > updatedAt) place -= 1;
    list.splice(place, 0, position);
  }

  io(): IoCount {
    const count = this.count;
    this.count = Floor.zero();
    return count;
  }

  private row(table: Table, position: number): unknown {
    const handle = this.file(table);
    const at = this.indexed().offsets[table][position]!;
    const header = new Uint8Array(4);
    this.read(handle, header, at);
    const bytes = new Uint8Array(new DataView(header.buffer).getUint32(0, true));
    this.read(handle, bytes, at + 4);
    return JSON.parse(this.decoder.decode(bytes));
  }

  private indexed(): Index {
    if (this.index === undefined) throw new Error("hand-coded oracle holds no index");
    return this.index;
  }

  private file(name: string): SyncHandle {
    const handle = this.handles.get(name);
    if (handle === undefined) throw new Error(`floor file ${name} is not open`);
    return handle;
  }

  private read(handle: SyncHandle, bytes: Uint8Array, at: number): void {
    const started = performance.now();
    const read = handle.read(bytes, { at });
    this.count.reads += 1;
    this.count.readBytes += read;
    this.count.readMs += performance.now() - started;
  }

  private write(handle: SyncHandle, bytes: Uint8Array, at: number): void {
    const started = performance.now();
    const written = handle.write(bytes, { at });
    this.count.writes += 1;
    this.count.writeBytes += written;
    this.count.writeMs += performance.now() - started;
  }

  private flush(handle: SyncHandle): void {
    const started = performance.now();
    handle.flush();
    this.count.flushes += 1;
    this.count.flushMs += performance.now() - started;
  }
}

let floor: Floor | undefined;

self.addEventListener("message", async (event: MessageEvent) => {
  const { id, op, args } = event.data as { id: number; op: string; args: unknown[] };
  try {
    let result: unknown = null;
    if (op === "open") {
      floor = new Floor(args[0] as string);
      await floor.open();
    } else {
      const target = floor;
      if (target === undefined) throw new Error("floor store is not open");
      const call = Reflect.get(target, op) as (...values: unknown[]) => unknown;
      result = call.apply(target, args);
      if (op === "close") floor = undefined;
    }
    self.postMessage(
      { id, result },
      { transfer: result instanceof Uint8Array ? [result.buffer] : [] },
    );
  } catch (error) {
    self.postMessage({ id, error: String(error) });
  }
});
