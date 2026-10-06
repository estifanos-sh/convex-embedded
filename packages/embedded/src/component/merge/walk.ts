import { hostedError } from "../../lib/error";
import type { Doc, QueryCtx } from "../server";
import type { Anchors } from "./edit";
import type { Tail } from "./field";
import { Arena } from "./arena";
import { Projection } from "./projection";

/**
 * A field's order as a hosted edit reads it: where a container ends, what precedes an item, and
 * what a text renders at an index, from the field's projection, never its history. A field no
 * group has reached is empty.
 */
export class Walk implements Anchors {
  #projection: Promise<Projection> | undefined;

  constructor(
    private readonly ctx: QueryCtx,
    private readonly field: Doc<"fields"> | null,
    private readonly tail: Tail | undefined,
    private readonly arena = new Arena(ctx),
  ) {}

  async last(container: string): Promise<string | null> {
    if (this.field === null) return null;
    return Walk.#answered(await (await this.#open()).last(container));
  }

  async preceding(container: string, anchor: string, text: boolean): Promise<string | null> {
    if (this.field === null)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "An edit names an item the field lacks.");
    return Walk.#answered(await (await this.#open()).preceding(container, anchor, text));
  }

  async locate(container: string, index: number) {
    if (this.field === null) return null;
    return Walk.#answered(await (await this.#open()).locate(container, index));
  }

  #open(): Promise<Projection> {
    const field = this.field;
    if (field === null) throw hostedError("EMBEDDED_INVARIANT", "An empty field has no order.");
    this.#projection ??= Projection.open(this.ctx, field, this.tail, this.arena).then(
      (projection) => {
        if (projection === undefined) throw Walk.#unanswered();
        return projection;
      },
    );
    return this.#projection;
  }

  static #answered<T>(value: T | undefined): T {
    if (value === undefined) throw Walk.#unanswered();
    return value;
  }

  static #unanswered() {
    return hostedError(
      "EMBEDDED_UNSUPPORTED",
      "The field's order cannot answer this edit at its cut.",
    );
  }
}
