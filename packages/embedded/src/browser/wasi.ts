import { EmbeddedError } from "../lib/error";
import { getTimerTime, getWallTime } from "../lib/time";

const SUCCESS = 0;
const BADF = 8;
const INVAL = 28;
const NOTCAPABLE = 76;
const CHARACTER_DEVICE = 2;
const SUBSCRIPTION_BYTES = 48;
const EVENT_BYTES = 32;
const CLOCK_ABSOLUTE = 1;
// `getRandomValues` fills at most this many bytes a call.
const RANDOM_CHUNK = 65_536;

/**
 * The WASI preview 1 imports the browser module links against, for a process with no files, no
 * environment and no preopened directories: its storage reaches OPFS through its own imports.
 * Standard output and error are line-buffered to `line`; a sleep waits on an atomic that nothing
 * wakes, which a worker may do.
 */
export class Wasi {
  private readonly pending = new Map<number, string>();
  private readonly decoder = new TextDecoder();
  private readonly idle = new Int32Array(new SharedArrayBuffer(4));

  constructor(
    private readonly memory: { buffer: ArrayBufferLike },
    private readonly line: (fd: number, text: string) => void,
  ) {}

  private view(): DataView {
    return new DataView(this.memory.buffer);
  }

  private now(clock: number): bigint {
    const millis = clock === 0 ? getWallTime() : getTimerTime();
    return BigInt(Math.round(millis * 1e6));
  }

  private write(fd: number, bytes: Uint8Array): void {
    const text = (this.pending.get(fd) ?? "") + this.decoder.decode(bytes, { stream: true });
    const lines = text.split("\n");
    this.pending.set(fd, lines.pop() ?? "");
    for (const line of lines) this.line(fd, line);
  }

  private sleep(nanos: bigint): void {
    if (nanos > 0n) Atomics.wait(this.idle, 0, 0, Number(nanos) / 1e6);
  }

  imports(): Record<string, (...args: never[]) => number | undefined> {
    return {
      random_get: (ptr: number, len: number) => {
        for (let at = 0; at < len; at += RANDOM_CHUNK) {
          // A view of shared memory is refused, so each chunk is drawn apart and copied in.
          const chunk = crypto.getRandomValues(new Uint8Array(Math.min(RANDOM_CHUNK, len - at)));
          new Uint8Array(this.memory.buffer).set(chunk, ptr + at);
        }
        return SUCCESS;
      },
      environ_get: () => SUCCESS,
      environ_sizes_get: (count: number, size: number) => {
        const view = this.view();
        view.setUint32(count, 0, true);
        view.setUint32(size, 0, true);
        return SUCCESS;
      },
      clock_time_get: (clock: number, _precision: bigint, out: number) => {
        if (clock > 3) return INVAL;
        this.view().setBigUint64(out, this.now(clock), true);
        return SUCCESS;
      },
      fd_close: () => BADF,
      fd_fdstat_get: (fd: number, out: number) => {
        if (fd > 2) return BADF;
        new Uint8Array(this.memory.buffer).fill(0, out, out + 24);
        this.view().setUint8(out, CHARACTER_DEVICE);
        return SUCCESS;
      },
      fd_prestat_get: () => BADF,
      fd_prestat_dir_name: () => BADF,
      fd_readdir: () => BADF,
      fd_write: (fd: number, iovs: number, count: number, written: number) => {
        if (fd !== 1 && fd !== 2) return BADF;
        const view = this.view();
        let total = 0;
        for (let index = 0; index < count; index++) {
          const ptr = view.getUint32(iovs + index * 8, true);
          const len = view.getUint32(iovs + index * 8 + 4, true);
          this.write(fd, new Uint8Array(this.memory.buffer, ptr, len).slice());
          total += len;
        }
        view.setUint32(written, total, true);
        return SUCCESS;
      },
      path_filestat_get: () => NOTCAPABLE,
      path_open: () => NOTCAPABLE,
      path_readlink: () => NOTCAPABLE,
      path_remove_directory: () => NOTCAPABLE,
      path_unlink_file: () => NOTCAPABLE,
      poll_oneoff: (input: number, output: number, subscriptions: number, events: number) => {
        const view = this.view();
        let wait: bigint | undefined;
        for (let index = 0; index < subscriptions; index++) {
          const at = input + index * SUBSCRIPTION_BYTES;
          if (view.getUint8(at + 8) !== 0) return NOTCAPABLE;
          const clock = view.getUint32(at + 16, true);
          const timeout = view.getBigUint64(at + 24, true);
          const flags = view.getUint16(at + 40, true);
          const relative = (flags & CLOCK_ABSOLUTE) === 0 ? timeout : timeout - this.now(clock);
          wait = wait === undefined || relative < wait ? relative : wait;
        }
        if (wait !== undefined) this.sleep(wait);
        const after = this.view();
        for (let index = 0; index < subscriptions; index++) {
          const at = output + index * EVENT_BYTES;
          new Uint8Array(this.memory.buffer).fill(0, at, at + EVENT_BYTES);
          after.setBigUint64(
            at,
            after.getBigUint64(input + index * SUBSCRIPTION_BYTES, true),
            true,
          );
        }
        after.setUint32(events, subscriptions, true);
        return SUCCESS;
      },
      proc_exit: (code: number) => {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          `browser WASM module exited with status ${code}`,
        );
      },
      sched_yield: () => SUCCESS,
    };
  }
}
