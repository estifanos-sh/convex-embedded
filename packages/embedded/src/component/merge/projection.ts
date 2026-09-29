import { ROOT } from "../../merge/frame";
import { Refusal } from "../../merge/refusal";
import type { Doc, QueryCtx } from "../server";
import { Arena } from "./arena";
import { Fields, type Tail } from "./field";
import { Order, Unindexable } from "./order";
import { Finding, Tree } from "./tree";

/**
 * A text field's rendered text without its history: the order its newest checkpoint's arena keeps,
 * with the tail that checkpoint has not folded applied on top in memory. A splice reads the pages
 * on the paths to the scalars it names, and the text reads the pages holding what renders; neither
 * reads a hidden scalar's page unless one shares it.
 *
 * Every answer is `undefined` where the arena cannot give it — a checkpoint without a values index,
 * a tail that does not decode, holds a visibility group or names what the order does not hold, or
 * a page that is not what its parent names — and the caller folds the field instead.
 */
export class Projection {
  private constructor(
    private readonly order: Order,
    readonly tail: Tail,
  ) {}

  /** The projection of `field`, standing on `tail` when the caller already read it. */
  static async open(
    ctx: QueryCtx,
    field: Doc<"fields">,
    read?: Tail,
  ): Promise<Projection | undefined> {
    let tail = read;
    try {
      tail ??= await new Fields(ctx).tail(field);
    } catch (error) {
      if (error instanceof Refusal) return undefined;
      throw error;
    }
    const arena = tail.checkpoint?.arena;
    const stood = arena !== undefined && "build" in arena ? arena : undefined;
    if (tail.checkpoint !== undefined && stood?.values === undefined) return undefined;
    if (
      tail.frames.some(({ group }) =>
        group.operations.some((operation) => operation.type === "groupVisibilityAssign"),
      )
    ) {
      return undefined;
    }
    const arenas = new Arena(ctx);
    const build = stood?.build ?? `${field.epoch}`;
    const order = arenas.order(
      field._id,
      build,
      arenas.lookup(field._id, build, stood?.values ?? Tree.empty),
    );
    const applied = await Projection.#read(async () => {
      for (const { group } of tail.frames) {
        const height = tail.heights.get(group.id);
        if (height === undefined) throw new Unindexable(`tail group ${group.id} is not placed`);
        for (const operation of group.operations) {
          if (Order.ordering(operation)) await order.apply(operation, height);
        }
      }
      return true;
    });
    return applied === undefined ? undefined : new Projection(order, tail);
  }

  static async #read<T>(read: () => Promise<T>): Promise<T | undefined> {
    try {
      return await read();
    } catch (error) {
      if (error instanceof Unindexable || error instanceof Finding) return undefined;
      throw error;
    }
  }

  /** The rendered text. */
  value(): Promise<string | undefined> {
    return Projection.#read(async () => this.order.text(ROOT, 0, await this.order.length(ROOT)));
  }

  /** The unit `container` walks last, rendered or not; `null` for an empty container. */
  last(container: string): Promise<string | null | undefined> {
    return Projection.#read(() => this.order.last(container));
  }

  /** The unit `container` walks just before `anchor`, rendered or not; `null` at its start. */
  preceding(container: string, anchor: string, text: boolean): Promise<string | null | undefined> {
    return Projection.#read(async () => {
      const found = await this.order.preceding(container, anchor, text);
      if (found === undefined) throw new Unindexable(`order of ${container} holds no ${anchor}`);
      return found;
    });
  }

  /** The scalar the text `container` renders at `index` and its value; `null` past its end. */
  locate(
    container: string,
    index: number,
  ): Promise<{ scalar: string; value: string } | null | undefined> {
    return Projection.#read(async () => {
      if (index >= (await this.order.length(container))) return null;
      const [scalar] = await this.order.scalars(container, index, 1);
      if (scalar === undefined) return null;
      return { scalar, value: await this.order.text(container, index, 1) };
    });
  }
}
