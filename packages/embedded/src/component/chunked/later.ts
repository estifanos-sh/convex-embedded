/** {@link Follow} */
import type { Address } from "../../sequence/chunk/fold";
import { Key, resolveRun } from "../../sequence/chunk/key";
import type { Op } from "../../sequence/chunk/op";
import type { Router } from "../../sequence/chunk/router";
import { Seg } from "../../sequence/chunk/seg";
import { type Span, Text } from "../../sequence/chunk/text";
import type { Landed } from "./folds";
import type { Follow } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Follow} */
export class Later {
  readonly #gone = new Map<string, Text>();
  readonly #painted = new Map<string, Text>();

  constructor(private readonly router: Router) {}

  /** {@link Follow} */
  leaves({ index, ops: edits }: Landed): boolean {
    return [...edits].reverse().every(({ address, ops }) =>
      [...ops].reverse().every((op) =>
        this.#left(
          op,
          op.spans.map((span) => ({ ...span, run: resolveRun(span.run, [index]) })),
          address,
        ),
      ),
    );
  }

  #left(op: Op, spans: readonly Span[], address: Address): boolean {
    switch (op.kind) {
      case "insert":
        return spans.every((span) => Later.#held(this.#gone, span, address, this.router) === 0);
      case "delete":
        for (const span of spans) this.#take(this.#gone, span, address);
        return true;
      case "mark": {
        const on = [op.key, ...address];
        const left = spans.some((span) => this.#marked(span, on, address));
        for (const span of spans) this.#take(this.#painted, span, on);
        return left;
      }
      case "put":
      case "drop":
      case "move":
      case "set":
      case "nest":
      case "hang":
      case "keyed":
      case "ahead":
        return false;
    }
  }

  #marked(span: Span, on: Address, address: Address): boolean {
    const painted = this.#painted.get(Later.#at(span, on));
    const bare = painted?.gaps(span, painted.held(this.router, span)) ?? [
      [span.off, span.off + span.len] as const,
    ];
    return bare.some(([lo, hi]) => {
      const part = { run: span.run, off: lo, len: hi - lo };
      return Later.#held(this.#gone, part, address, this.router) < part.len;
    });
  }

  #take(from: Map<string, Text>, span: Span, on: Address): void {
    const at = Later.#at(span, on);
    let taken = from.get(at);
    if (taken === undefined) from.set(at, (taken = new Text()));
    taken.strike(this.router, span);
    taken.keep(this.router, new Seg(span.run, span.off, span.len, ""));
  }

  static #held(
    this: void,
    from: ReadonlyMap<string, Text>,
    span: Span,
    on: Address,
    router: Router,
  ): number {
    const pieces = from.get(Later.#at(span, on))?.held(router, span).pieces ?? [];
    return pieces.reduce((n, piece) => n + piece.len, 0);
  }

  static #at(this: void, span: Span, on: Address): string {
    return JSON.stringify([Key.char(span.run, span.off).inc ?? null, ...on]);
  }
}
