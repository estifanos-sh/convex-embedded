import { EmbeddedInvariantError, storageError } from "../lib/error";
import type { NativeBinding, Read, ReadAnswer } from "./call";

interface Queued {
  read: Read;
  resolve: (answer: ReadAnswer) => void;
  reject: (error: unknown) => void;
}

/**
 * The core's reads (`crates/device/src/reads.rs`): each crosses as one `read` call, answered on
 * the calling thread; a call of several answers them in order, one failing alone.
 */
export class StoreReads {
  private queued: Queued[] = [];

  constructor(private readonly native: Pick<NativeBinding, "read">) {}

  /**
   * The answer to `read`, asked with every read made before the turn's synchronous work ends: a
   * run's concurrent gets cross together in one `read` call, never one each.
   */
  turn(read: Read): Promise<ReadAnswer> {
    return new Promise((resolve, reject) => {
      if (this.queued.length === 0) queueMicrotask(() => this.flush());
      this.queued.push({ read, resolve, reject });
    });
  }

  private flush(): void {
    const queued = this.queued;
    this.queued = [];
    try {
      const answers = this.many(queued.map((entry) => entry.read));
      for (const [at, entry] of queued.entries()) {
        const answer = answers[at];
        if (answer === undefined)
          entry.reject(new EmbeddedInvariantError("a read went unanswered"));
        else entry.resolve(answer);
      }
    } catch (error) {
      for (const entry of queued) entry.reject(error);
    }
  }

  /** The answers to `reads`, in order. */
  many(reads: readonly Read[]): ReadAnswer[] {
    const answers = this.native.read(reads);
    if (answers.length !== reads.length)
      throw new EmbeddedInvariantError("the core answered a different number of reads");
    return answers;
  }

  /** The answer to `read`, of the kind it asks for. */
  one<K extends ReadAnswer["kind"]>(read: Read, kind: K): Extract<ReadAnswer, { kind: K }> {
    const [answer] = this.many([read]);
    return StoreReads.kind(answer, kind);
  }

  /** `answer` as the kind its read asks for; a failed read throws its typed error. */
  static kind<K extends ReadAnswer["kind"]>(
    answer: ReadAnswer | undefined,
    kind: K,
  ): Extract<ReadAnswer, { kind: K }> {
    if (answer?.kind === "failed") throw storageError(answer.error);
    if (StoreReads.has(answer, kind)) return answer;
    throw new EmbeddedInvariantError(`the core answered a ${answer?.kind} for a ${kind} read`);
  }

  private static has<K extends ReadAnswer["kind"]>(
    answer: ReadAnswer | undefined,
    kind: K,
  ): answer is Extract<ReadAnswer, { kind: K }> {
    return answer?.kind === kind;
  }
}
