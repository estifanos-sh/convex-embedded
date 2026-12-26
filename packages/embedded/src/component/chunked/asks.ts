/** {@link Hosted} */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Address } from "../../sequence/chunk/fold";
import type { Hosted } from "../../../../../docs/spec/fields/log.yaml";
import type { Doc } from "../server";
import type { Reads } from "./store";

export type Ask =
  | {
      readonly kind: "parts";
      readonly store: Reads;
      readonly field: string;
      readonly incs: readonly number[];
      readonly address: Address | undefined;
    }
  | {
      readonly kind: "ahead";
      readonly store: Reads;
      readonly field: string;
      readonly runs: readonly (readonly Address[])[];
    }
  | {
      readonly kind: "map";
      readonly store: Reads;
      readonly field: string;
      readonly inc: number;
      readonly address: Address | undefined;
    };

export type Answer =
  | { readonly kind: "parts"; readonly docs: Doc<"chunkBodies">[][] }
  | { readonly kind: "map"; readonly doc: Doc<"chunkMaps"> | null }
  | { readonly kind: "ahead" };

export type Asked<T> = Generator<Ask, T, Answer>;

export class Asks<T> {
  constructor(private readonly asked: Asked<T>) {}

  async answered(): Promise<T> {
    let step = this.asked.next();
    while (step.done !== true) {
      const ask = step.value;
      step = this.asked.next(await Asks.#answer(ask));
    }
    return step.value;
  }

  static async #answer(this: void, ask: Ask): Promise<Answer> {
    switch (ask.kind) {
      case "parts":
        return { kind: "parts", docs: await ask.store.parts(ask.field, ask.incs, ask.address) };
      case "map":
        return { kind: "map", doc: await ask.store.map(ask.field, ask.inc, ask.address) };
      case "ahead":
        await ask.store.ahead(ask.field, ask.runs);
        return { kind: "ahead" };
    }
  }

  /** {@link Hosted} */
  held(): T {
    const step = this.asked.next();
    if (step.done !== true)
      throw new EmbeddedInvariantError(
        `chunked: a held field asks its store for ${step.value.kind}`,
      );
    return step.value;
  }

  static parts(this: void, answer: Answer): Doc<"chunkBodies">[][] {
    if (answer.kind !== "parts")
      throw new EmbeddedInvariantError(`chunked: ${answer.kind} answers parts`);
    return answer.docs;
  }

  static map(this: void, answer: Answer): Doc<"chunkMaps"> | null {
    if (answer.kind !== "map")
      throw new EmbeddedInvariantError(`chunked: ${answer.kind} answers a map`);
    return answer.doc;
  }
}
