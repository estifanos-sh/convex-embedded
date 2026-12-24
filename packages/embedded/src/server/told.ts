import type { Landed, PushAnswer } from "./batch";
import { Paged } from "./paged";
import type { Batch } from "../../../../docs/spec/sync/push.yaml";

/** {@link Batch} */
export class Told {
  readonly #answers: PushAnswer["answers"];
  readonly #chunks = new Map<string, Landed>();
  readonly #grants: NonNullable<PushAnswer["grants"]>;
  readonly #segments = new Map<string, number>();
  #trace: PushAnswer["trace"];
  readonly #unbound: Pick<PushAnswer, "unbound">;

  constructor(first: PushAnswer) {
    this.#answers = [...first.answers];
    this.#grants = [...(first.grants ?? [])];
    this.#trace = first.trace;
    this.#unbound = first.unbound === undefined ? {} : { unbound: first.unbound };
    this.#land(first);
  }

  /** docs/spec/sync/push.yaml, Behind */
  filed(counter: number | undefined): boolean {
    const last = this.#answers.at(-1);
    return (
      last !== undefined &&
      counter !== undefined &&
      (last.readyThrough === undefined || last.readyThrough >= counter - 1)
    );
  }

  join(answer: PushAnswer): void {
    this.#answers.push(...answer.answers);
    this.#grants.push(...(answer.grants ?? []));
    this.#trace = { ...answer.trace, contexts: this.#trace.contexts + answer.trace.contexts };
    this.#land(answer);
  }

  #land({ chunks, trace }: PushAnswer): void {
    for (const landed of Paged.decode(chunks ?? [])) this.#chunks.set(landed.field, landed);
    for (const { name, ms } of trace.segments)
      this.#segments.set(name, (this.#segments.get(name) ?? 0) + ms);
  }

  get answer(): PushAnswer {
    return {
      answers: this.#answers,
      ...(this.#chunks.size === 0 ? {} : { chunks: Paged.encode([...this.#chunks.values()]) }),
      ...(this.#grants.length === 0 ? {} : { grants: this.#grants }),
      ...this.#unbound,
      trace: {
        ...this.#trace,
        segments: [...this.#segments].map(([name, ms]) => ({ name, ms })),
      },
    };
  }
}
