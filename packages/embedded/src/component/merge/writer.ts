import { hostedError } from "../../lib/error";
import { Clock } from "../../merge/clock";
import { ROOT, decodeScalarText, operationText } from "../../merge/frame";
import { compareBytes, hostedWriter, unhex } from "../../merge/identity";
import { inadmissible } from "../../merge/inadmissible";
import { Token } from "../../merge/token";
import type { QueryCtx } from "../server";
import { groupId, type MergeKind } from "./engine";
import { Fields } from "./field";
import { Walk } from "./walk";

type At = { table: string; rowId: string; field: string; kind: MergeKind };

/**
 * A field's hosted writer: the group it authors next and what that group stands on. A mutation no
 * device ran names its edits' identities by `scope` before the component authors them, in the
 * same transaction, so nothing moves the writer between the two.
 */
export class Writer {
  readonly #fields: Fields;

  constructor(private readonly ctx: QueryCtx) {
    this.#fields = new Fields(ctx);
  }

  /** The group the writer authors next, and the field and epoch its identities name. */
  async scope(at: At): Promise<{ group: ArrayBuffer; lineage: ArrayBuffer; epoch: number }> {
    const next = await this.next(at);
    return {
      group: groupId(next.actor, next.counter).slice().buffer,
      lineage: next.lineage.slice().buffer,
      epoch: next.epoch,
    };
  }

  /** The scalar the text `container` (`null` for the root) renders at `index`, and its value. */
  async locate(
    at: At,
    container: { bytes: ArrayBuffer; key: string } | null,
    index: number,
  ): Promise<{ scalar: ArrayBuffer; value: string } | null> {
    const next = await this.next(at);
    if (next.found === null) return null;
    const named = container === null ? undefined : Token.decode(container);
    if (
      container !== null &&
      (named?.kind !== "container" ||
        compareBytes(named.scope.lineage, next.lineage) !== 0 ||
        named.scope.epoch !== BigInt(next.epoch))
    ) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A located container is not the field's.");
    }
    const found = await new Walk(this.ctx, next.found, next.tail).locate(
      named === undefined ? ROOT : operationText(named.raw),
      index,
    );
    const scalar = found === null ? undefined : decodeScalarText(found.scalar);
    if (found === null || scalar === undefined) return null;
    return { scalar: scalar.slice().buffer, value: found.value };
  }

  /**
   * The writer and what its next group stands on: the field's stored clock and the writer's next
   * counter on it, or the folded field where the clock withholds a group.
   */
  async next(at: At) {
    const found = await this.#fields.read(at);
    if (found && found.kind !== at.kind) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge field kind does not match the active field.",
      );
    }
    if (found?.detached) throw inadmissible("targetNotLive");
    const epoch = found?.epoch ?? (await this.#fields.epoch(at)) ?? 0;
    const actor = unhex(await hostedWriter(at, epoch));
    const lineage = unhex(await this.#fields.canonical(found ?? at));
    const tail = found === null ? undefined : await this.#fields.tail(found);
    const clock = found === null ? new Clock(BigInt(epoch)) : await this.#fields.clock(found, tail);
    if (clock !== undefined) {
      const held = clock.context.leaves.find((leaf) => compareBytes(leaf.actor, actor) === 0);
      const counter = held === undefined ? 0n : held.counter + 1n;
      return { found, epoch, actor, lineage, tail, clock, counter, engine: undefined };
    }
    if (found === null)
      throw hostedError("EMBEDDED_INVARIANT", "An empty field withholds no group.");
    const engine = (await this.#fields.fold(found)).engine;
    return { found, epoch, actor, lineage, tail, clock, counter: engine.counter(actor), engine };
  }
}
