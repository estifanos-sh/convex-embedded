import { EmbeddedInvariantError, embeddedFailure } from "../lib/error";
import type { NativePort, Read, ReadAnswer } from "./call";
import type { Receivers } from "../../../../docs/spec/runtime/port.yaml";
import type { Reads } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link Receivers} {@link Reads} */
export class StoreReads {
  constructor(private readonly native: Pick<NativePort, "read">) {}

  /** {@link Receivers} {@link Reads} */
  async many(reads: readonly Read[]): Promise<ReadAnswer[]> {
    const answers = await this.native.read(reads);
    if (answers.length !== reads.length)
      throw new EmbeddedInvariantError("the core answered a different number of reads");
    return answers;
  }

  /** {@link Receivers} {@link Reads} */
  async one<K extends ReadAnswer["kind"]>(
    read: Read,
    kind: K,
  ): Promise<Extract<ReadAnswer, { kind: K }>> {
    const [answer] = await this.many([read]);
    return StoreReads.kind(answer, kind);
  }

  /** {@link Receivers} {@link Reads} */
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
