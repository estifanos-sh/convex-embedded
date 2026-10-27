import { EmbeddedInvariantError, embeddedFailure } from "../lib/error";
import type { NativeBinding, Read, ReadAnswer } from "./call";

/**
 * The core's reads (`crates/kernel/src/reads.rs`): each crosses as one `read` call; a call of
 * several answers them in order, one failing alone.
 */
export class StoreReads {
  constructor(private readonly native: Pick<NativeBinding, "read">) {}

  /** The answers to `reads`, in order. */
  async many(reads: readonly Read[]): Promise<ReadAnswer[]> {
    const answers = await this.native.read(reads);
    if (answers.length !== reads.length)
      throw new EmbeddedInvariantError("the core answered a different number of reads");
    return answers;
  }

  /** The answer to `read`, of the kind it asks for. */
  async one<K extends ReadAnswer["kind"]>(
    read: Read,
    kind: K,
  ): Promise<Extract<ReadAnswer, { kind: K }>> {
    const [answer] = await this.many([read]);
    return StoreReads.kind(answer, kind);
  }

  /** `answer` as the kind its read asks for; a failed read throws its typed error. */
  static kind<K extends ReadAnswer["kind"]>(
    answer: ReadAnswer | undefined,
    kind: K,
  ): Extract<ReadAnswer, { kind: K }> {
    if (answer?.kind === "failed") throw embeddedFailure(answer.failure);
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
