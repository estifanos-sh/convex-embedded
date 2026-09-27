import { Opfs } from "./opfs";
import { EmbeddedError, EmbeddedInvariantError } from "../lib/error";
import { record } from "../lib/record";
import { decodeThreadLoad, type ThreadLoad, type ThreadMessage } from "./threads";
import { Wasi } from "./wasi";

declare const self: {
  onmessage: ((event: { data: unknown }) => void) | null;
  postMessage(message: ThreadMessage): void;
};

/**
 * A thread of the browser module: the module instantiated again on the owner's memory, running one
 * thread's start routine at a time. It owns no files, and every thread it would spawn and every
 * ring of the host queue goes to the owner.
 */
class Thread {
  private constructor(private readonly instance: WebAssembly.Instance) {}

  static open({ module, memory, ids }: ThreadLoad): Thread {
    const post = (message: ThreadMessage) => self.postMessage(message);
    const wasi = new Wasi(memory, (_fd, line) => {
      console.error(line);
      post({ kind: "line", line });
    });
    return new Thread(
      new WebAssembly.Instance(module, {
        env: {
          ...Opfs.stub(),
          binding_notify: () => post({ kind: "notify" }),
          memory,
        },
        wasi: {
          "thread-spawn": (start: number) => {
            const id = Atomics.add(ids, 0, 1) + 1;
            post({ kind: "spawn", id, start });
            return id;
          },
        },
        wasi_snapshot_preview1: wasi.imports(),
      }),
    );
  }

  /** Runs one thread's start routine; a trap leaves this worker unusable, so it tells the owner. */
  run(data: unknown): void {
    const fields = record(data);
    const { id, start } = fields ?? {};
    const entry = this.instance.exports.wasi_thread_start;
    try {
      if (typeof id !== "number" || typeof start !== "number")
        throw new EmbeddedInvariantError("not a thread start");
      if (typeof entry !== "function")
        throw new EmbeddedError("EMBEDDED_RUNTIME", "the module exports no wasi_thread_start");
      Reflect.apply(entry, undefined, [id, start]);
      self.postMessage({ kind: "done" });
    } catch (error) {
      self.postMessage({
        kind: "trap",
        message: error instanceof Error ? `${error.name}: ${error.message}` : String(error),
      });
    }
  }
}

self.onmessage = ({ data }) => {
  const load = decodeThreadLoad(data);
  if (load === undefined) {
    self.postMessage({ kind: "trap", message: "a thread worker was not handed its module" });
    return;
  }
  const thread = Thread.open(load);
  self.onmessage = (event) => thread.run(event.data);
};
