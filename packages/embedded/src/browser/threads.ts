import { record, text } from "../lib/record";

export type ThreadWorker = {
  addEventListener(type: "message", callback: (event: unknown) => void): void;
  addEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  postMessage(message: unknown): void;
  removeEventListener(type: "message", callback: (event: unknown) => void): void;
  terminate?(): void;
};

/** What a thread worker is handed once, before its first thread. */
export interface ThreadLoad {
  module: WebAssembly.Module;
  memory: WebAssembly.Memory;
  /** The last thread id handed out, shared so a thread spawns without asking the owner first. */
  ids: Int32Array;
}

/** A thread worker's first message, or `undefined` for anything else. */
export function decodeThreadLoad(value: unknown): ThreadLoad | undefined {
  const fields = record(value);
  const { module, memory, ids } = fields ?? {};
  return module instanceof WebAssembly.Module &&
    memory instanceof WebAssembly.Memory &&
    ids instanceof Int32Array
    ? { module, memory, ids }
    : undefined;
}

/** What a thread worker tells the worker that owns the module. */
export type ThreadMessage =
  | { kind: "notify" }
  | { kind: "spawn"; id: number; start: number }
  | { kind: "line"; line: string }
  | { kind: "done" }
  | { kind: "trap"; message: string };

interface ThreadHost {
  /** The host queue has a message. */
  notify(): void;
  line(line: string): void;
  /** A thread trapped: a panic aborted the module it shares, so the module is broken for good. */
  trap(message: string): void;
}

/**
 * The threads one module instance spawned (WASI threads: `thread-spawn`, then the module's
 * `wasi_thread_start` in a worker of its own on the same memory). Every thread worker is this
 * owner's, whichever thread spawned it; one that finished runs the next. Closing terminates them.
 */
export class Threads {
  readonly ids = new Int32Array(new SharedArrayBuffer(4));
  private readonly workers = new Set<ThreadWorker>();
  private readonly idle: ThreadWorker[] = [];

  constructor(
    private readonly load: Omit<ThreadLoad, "ids">,
    private readonly create: () => ThreadWorker,
    private readonly host: ThreadHost,
  ) {}

  /** A new thread running the module's start routine `start`, answering its id. */
  spawn(start: number): number {
    const id = Atomics.add(this.ids, 0, 1) + 1;
    this.start(id, start);
    return id;
  }

  private start(id: number, start: number): void {
    const worker = this.idle.pop() ?? this.open();
    worker.postMessage({ id, start });
  }

  private open(): ThreadWorker {
    const worker = this.create();
    this.workers.add(worker);
    worker.addEventListener("message", (event) => {
      const message = decodeThreadMessage(record(event)?.data);
      if (message === undefined) return;
      switch (message.kind) {
        case "notify":
          this.host.notify();
          return;
        case "spawn":
          this.start(message.id, message.start);
          return;
        case "line":
          this.host.line(message.line);
          return;
        case "done":
          this.idle.push(worker);
          return;
        case "trap":
          this.host.line(message.message);
          this.workers.delete(worker);
          worker.terminate?.();
          this.host.trap(message.message);
          return;
      }
    });
    const load: ThreadLoad = { ...this.load, ids: this.ids };
    worker.postMessage(load);
    return worker;
  }

  close(): void {
    for (const worker of this.workers) {
      try {
        worker.terminate?.();
      } catch {}
    }
    this.workers.clear();
    this.idle.length = 0;
  }
}

function decodeThreadMessage(value: unknown): ThreadMessage | undefined {
  const fields = record(value);
  switch (fields?.kind) {
    case "notify":
    case "done":
      return { kind: fields.kind };
    case "spawn": {
      const { id, start } = fields;
      return typeof id === "number" && typeof start === "number"
        ? { kind: "spawn", id, start }
        : undefined;
    }
    case "line":
    case "trap": {
      const line = text(fields.line ?? fields.message);
      if (line === undefined) return undefined;
      return fields.kind === "line" ? { kind: "line", line } : { kind: "trap", message: line };
    }
    default:
      return undefined;
  }
}
