import { hostedError } from "../../lib/error";
import { Clock } from "../../merge/clock";
import { ROOT, decodeScalarText, operationText } from "../../merge/frame";
import { compareBytes, hostedWriter, unhex } from "../../merge/identity";
import { inadmissible } from "../../merge/inadmissible";
import { Token } from "../../merge/token";
import type { Infer } from "convex/values";
import type { Doc, QueryCtx } from "../server";
import type { cutValidator } from "../model";
import { FieldEngine, groupId, rootKind, type MergeKind } from "./engine";
import { Edit } from "./edit";
import { Materialize } from "../materialize";
import { Frame } from "../../merge/frame";
import { Fields } from "./field";
import { Walk } from "./walk";
import { Arena } from "./arena";
import { Finding } from "./tree";
import { View } from "./view";
import { Materialized } from "../../merge/materialize";
import { rich } from "../../merge/shape";
import { Paths } from "../../merge/clock";
import { Nodes } from "./nodes";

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
   * The group `plan` authors as the writer's next, `group`, standing on the field as it is: the
   * frame a mutation no device ran commits, or previews before it does.
   */
  async author(at: At, plan: string, group: Uint8Array) {
    const next = await this.next(at);
    if (compareBytes(groupId(next.actor, next.counter), group) !== 0)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "The field's hosted writer moved within one mutation.",
      );
    const operations = await Edit.compile(
      plan,
      group,
      rootKind(at.kind),
      { lineage: next.lineage, epoch: BigInt(next.epoch) },
      new Walk(this.ctx, next.found, next.tail),
    );
    const frame =
      next.clock !== undefined
        ? FieldEngine.frame(
            next.clock,
            next.lineage,
            next.actor,
            next.counter,
            operations,
            next.found === null
              ? undefined
              : await new Nodes(this.ctx, next.found, new Paths()).witness(next.clock, next.actor),
          )
        : next.engine?.authored(next.actor, operations);
    if (frame === undefined) throw hostedError("EMBEDDED_INVARIANT", "An edit stood on no field.");
    return { next, frame };
  }

  /**
   * What the field reads as with a mutation's edits so far placed on it: a hosted plan compiled
   * as the writer's next group, or the first `operations` of a device's carried group.
   */
  async preview(
    at: At,
    source:
      | { readonly plan: string; readonly group: ArrayBuffer }
      | { readonly update: ArrayBuffer; readonly operations: number },
  ): Promise<unknown> {
    const materialize = new Materialize(this.ctx);
    if ("plan" in source) {
      const { next, frame } = await this.author(at, source.plan, new Uint8Array(source.group));
      return await materialize.preview(next.found, at.kind, frame);
    }
    const carried = Frame.decode(new Uint8Array(source.update));
    const found = await this.#fields.read(at);
    if (source.operations >= carried.operations.length)
      return await materialize.preview(found, at.kind, carried);
    const operations = carried.operations.slice(0, source.operations);
    if (operations.length === 0)
      return (await materialize.read([{ ...at, fields: [at.field] }]))[0]?.values[at.field];
    const partial = new Frame(
      {
        groupId: carried.groupId,
        epoch: carried.epoch,
        authorContextRoot: unhex(carried.root),
        lineage: carried.lineage,
        witness: carried.witness,
      },
      operations,
    );
    return await materialize.preview(found, at.kind, partial);
  }

  /**
   * The field at the cut `update`'s one group was authored from, and the scalar its text renders
   * at each of `indexes`: the base a replay diffs the handler's write against. It is the arena's
   * state with the tail frames the group's author had seen, read as a hosted read reads it. A
   * group whose context predates the checkpoint is `stale`: the state no longer holds the history
   * its cut would read, so the field is answered as it stands and the group is judged by its
   * admission alone.
   */
  async cut(
    at: At,
    update: ArrayBuffer | undefined,
    indexes: readonly number[],
    shape?: unknown,
  ): Promise<Infer<typeof cutValidator>> {
    const frame = update === undefined ? undefined : Frame.decode(new Uint8Array(update));
    const found = await this.#fields.read(at);
    // A group authored before a restore names the epoch the restore replaced.
    if (found !== null && frame !== undefined && frame.epoch !== BigInt(found.epoch))
      throw inadmissible("foreignEpoch");
    const structured = at.kind === "doc" || rich(shape);
    if (found === null) {
      const engine = new FieldEngine(
        frame?.epoch ?? 0n,
        frame?.lineage ?? unhex(await this.#fields.canonical(at)),
      );
      return {
        value: engine.materialize(at.kind, shape),
        scalars: indexes.map(() => null),
        ...(structured
          ? {
              structure: {
                table: {},
                placements: {},
                epoch: Number(engine.epoch),
                lineage: unhex(engine.lineage).slice().buffer,
              },
            }
          : {}),
      };
    }
    const tail = await this.#fields.tail(found);
    const folded = await this.#fields.clock(found, { ...tail, frames: [], heights: new Map() });
    let frames: readonly Frame[] | undefined = tail.frames;
    if (frame !== undefined) {
      try {
        frames = await new Arena(this.ctx).seen(found, frame, folded, tail.frames);
      } catch (error) {
        if (error instanceof Finding) return await this.#folded(at, found, frame, indexes, shape);
        throw error;
      }
    }
    if (frames === undefined) {
      const [read] = await new Materialize(this.ctx).read([{ ...at, fields: [at.field] }]);
      const values: unknown = read?.values;
      const value =
        typeof values === "object" && values !== null && at.field in values
          ? Reflect.get(values, at.field)
          : null;
      return { value, scalars: indexes.map(() => null), stale: true };
    }
    const seen = { ...tail, frames };
    const structure = await (await View.open(this.ctx, found, seen))?.structured(rootKind(at.kind));
    // A restore's checkpoint has no arena until its rebuild publishes one.
    if (structure === undefined) return await this.#folded(at, found, frame, indexes, shape);
    const walk = new Walk(this.ctx, found, seen);
    const scalars = await Promise.all(
      indexes.map(async (index) => {
        const located = await walk.locate(ROOT, index);
        const scalar = located === null ? undefined : decodeScalarText(located.scalar);
        return scalar === undefined ? null : scalar.slice().buffer;
      }),
    );
    return {
      value: new Materialized(structure.table).project(ROOT, shape),
      scalars,
      ...(structured
        ? {
            structure: {
              table: structure.table,
              placements: structure.placements,
              epoch: found.epoch,
              lineage: unhex(await this.#fields.canonical(found)).slice().buffer,
            },
          }
        : {}),
    };
  }

  /**
   * The cut where the arena cannot answer it, read by folding the field: the group's context is
   * resolved against every group the field holds, and a context that never resolves is refused.
   */
  async #folded(
    at: At,
    found: Doc<"fields">,
    frame: Frame | undefined,
    indexes: readonly number[],
    shape?: unknown,
  ): Promise<Infer<typeof cutValidator>> {
    const engine = (await this.#fields.fold(found)).engine;
    const cut = engine.at(at.kind, frame, shape);
    if (cut === undefined) throw inadmissible("contextMismatch");
    return {
      value: cut.value,
      scalars: indexes.map((index) => {
        const text = cut.scalars[index];
        const scalar = text === undefined ? undefined : decodeScalarText(text);
        return scalar === undefined ? null : scalar.slice().buffer;
      }),
      ...(at.kind === "doc" || rich(shape)
        ? {
            structure: {
              table: cut.table,
              placements: cut.placements,
              epoch: Number(engine.epoch),
              lineage: unhex(engine.lineage).slice().buffer,
            },
          }
        : {}),
    };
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
    const clock =
      found === null ? new Clock(BigInt(epoch), lineage) : await this.#fields.clock(found, tail);
    if (clock !== undefined) {
      const held = clock.context.trie().get(actor);
      const counter = held === undefined ? 0n : held.counter + 1n;
      return { found, epoch, actor, lineage, tail, clock, counter, engine: undefined };
    }
    if (found === null)
      throw hostedError("EMBEDDED_INVARIANT", "An empty field withholds no group.");
    const engine = (await this.#fields.fold(found)).engine;
    return { found, epoch, actor, lineage, tail, clock, counter: engine.counter(actor), engine };
  }
}
