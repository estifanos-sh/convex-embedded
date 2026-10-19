import { EmbeddedError } from "../lib/error";
import type { Stand } from "./call";
import type { Hold, Performer } from "./performer";
import type { StoreReads } from "./reads";
import type { CallSurface } from "./types";

/**
 * The application's calls over a host's loop (`crates/device/src/calls.rs`): the core decides
 * when each may begin, the host runs it and ends it. A call the core refuses because the store
 * began to close rejects with its typed error.
 */
export class CoreCalls implements CallSurface {
  constructor(
    private readonly loop: Performer,
    private readonly reads: StoreReads,
  ) {}

  async exclusive<T>(stand: Stand, work: () => Promise<T>): Promise<T> {
    const hold = this.loop.hold(true, stand);
    if ((await hold.granted) === undefined) throw CoreCalls.left();
    return this.run(hold, work);
  }

  async fenced<T>(
    partition: string | undefined,
    work: () => Promise<T>,
  ): Promise<{ value: T } | undefined> {
    const hold = this.loop.hold(true, CoreCalls.partition(partition));
    if ((await hold.granted) === undefined) return undefined;
    return { value: await this.run(hold, work) };
  }

  async shared<T>(stand: Stand, work: () => Promise<T>, signal?: AbortSignal): Promise<T> {
    for (;;) {
      const hold = this.loop.hold(false, stand);
      const moves = await this.granted(hold, signal);
      try {
        const value = await work();
        if (this.moves(stand) === moves) return value;
      } catch (error) {
        if (this.moves(stand) === moves) throw error;
      } finally {
        this.loop.give({ kind: "done", call: hold.call });
      }
    }
  }

  async held<T>(partition: string | undefined, work: () => Promise<T>): Promise<T> {
    const stand = CoreCalls.partition(partition);
    const hold = this.loop.hold(false, stand);
    const moves = await hold.granted;
    if (moves === undefined) throw CoreCalls.left();
    try {
      const value = await work();
      if (this.moves(stand) !== moves) throw CoreCalls.left();
      return value;
    } finally {
      this.loop.give({ kind: "done", call: hold.call });
    }
  }

  async wait(stand: Stand, signal?: AbortSignal): Promise<void> {
    const hold = this.loop.hold(false, stand);
    await this.granted(hold, signal);
    this.loop.give({ kind: "done", call: hold.call });
  }

  async enter(key: string, token: string | undefined): Promise<void> {
    await this.loop.ask({ kind: "enter", key, ...(token === undefined ? {} : { token }) });
  }

  serves(stand: Stand): boolean {
    return this.reads.one({ kind: "stand", stand }, "standing").serves;
  }

  private async run<T>(hold: Hold, work: () => Promise<T>): Promise<T> {
    try {
      return await work();
    } finally {
      this.loop.give({ kind: "done", call: hold.call });
    }
  }

  private moves(stand: Stand): number {
    return this.reads.one({ kind: "stand", stand }, "standing").moves;
  }

  /**
   * The moves at the grant. A caller that is gone before it is told the core, which never runs
   * the call, and rejects with its reason.
   */
  private async granted(hold: Hold, signal: AbortSignal | undefined): Promise<number> {
    const moves = await CoreCalls.until(hold, signal, () => {
      this.loop.give({ kind: "abandon", call: hold.call });
    });
    if (moves === undefined) throw CoreCalls.left();
    return moves;
  }

  private static async until(
    hold: Hold,
    signal: AbortSignal | undefined,
    abandon: () => void,
  ): Promise<number | undefined> {
    if (signal === undefined) return hold.granted;
    const gone = new Promise<never>((_, reject) => {
      const abandoned = () => {
        abandon();
        reject(signal.reason);
      };
      if (signal.aborted) abandoned();
      else signal.addEventListener("abort", abandoned, { once: true });
    });
    return Promise.race([hold.granted, gone]);
  }

  private static partition(partition: string | undefined): Stand {
    return partition === undefined ? { kind: "any" } : { kind: "partition", key: partition };
  }

  private static left(): EmbeddedError {
    return new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "The store moved to another identity partition while this work ran; it was not applied.",
    );
  }
}
