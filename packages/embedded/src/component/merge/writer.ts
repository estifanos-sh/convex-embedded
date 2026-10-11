import { hostedError } from "../../lib/error";
import { Clock } from "../../merge/clock";
import { ROOT, decodeScalarText, operationText } from "../../merge/frame";
import { buffer, compareBytes, hostedWriter, unbinary } from "../../merge/identity";
import { inadmissible } from "../../merge/inadmissible";
import { Token } from "../../merge/token";
import { ConvexError, type Infer } from "convex/values";
import { record } from "../../lib/record";
import { ADMISSION_CODES } from "../../merge/refusal";
import type { QueryCtx } from "../server";
import type { cutValidator } from "../model";
import { FieldEngine, groupId, rootKind, type MergeKind } from "./engine";
import { Edit } from "./edit";
import { Materialize } from "../materialize";
import { Frame } from "../../merge/frame";
import { Fields } from "./field";
import { Walk } from "./walk";
import { Arena } from "./arena";
import { View } from "./view";
import { Materialized } from "../../merge/materialize";
import { rich } from "../../merge/shape";
import { Structure } from "../../merge/structure";
import { Nodes } from "./nodes";

type At = { table: string; rowId: string; field: string; kind: MergeKind };

/**
 * A field's hosted writer: the group it authors next and what that group stands on. A mutation no
 * device ran names its edits' identities by `scope` before the component authors them, in the
 * same transaction, so nothing moves the writer between the two.
 */
export class Writer {
  /**
   * No base the writer can name leaves at most `witnessChanges` actors past it, so the group cannot be
   * authored (AGENTS.md, "Admission laws", Witness).
   */
  static #unwitnessed(): never {
    throw inadmissible("limitExceeded");
  }

  readonly #fields: Fields;

  constructor(
    private readonly ctx: QueryCtx,
    private readonly arena = new Arena(ctx),
  ) {
    this.#fields = new Fields(ctx, arena);
  }

  /** The group the writer authors next, and the field its identities name. */
  async scope(at: At): Promise<{ group: ArrayBuffer; lineage: ArrayBuffer }> {
    const next = await this.next(at);
    return {
      group: groupId(next.actor, next.counter).slice().buffer,
      lineage: next.lineage.slice().buffer,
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
      (named?.kind !== "container" || compareBytes(named.scope.lineage, next.lineage) !== 0)
    ) {
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "A located container is not the field's.");
    }
    const found = await new Walk(this.ctx, next.found, next.tail, this.arena).locate(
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
  async author(at: At, plan: Uint8Array, group: Uint8Array) {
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
      { lineage: next.lineage },
      new Walk(this.ctx, next.found, next.tail, this.arena),
    );
    const frame = FieldEngine.frame(
      next.clock,
      next.lineage,
      next.actor,
      next.counter,
      operations,
      next.found === null
        ? undefined
        : ((await new Nodes(this.ctx, next.found, next.clock.paths).witness(
            next.clock,
            next.actor,
          )) ?? Writer.#unwitnessed()),
    );
    return { next, frame };
  }

  /**
   * What the field reads as with a mutation's edits so far placed on it: a hosted plan compiled
   * as the writer's next group, or the first `operations` of a device's carried group.
   */
  async preview(
    at: At,
    source:
      | { readonly plan: ArrayBuffer; readonly group: ArrayBuffer }
      | { readonly update: ArrayBuffer; readonly operations: number },
  ): Promise<unknown> {
    const materialize = new Materialize(this.ctx, this.arena);
    if ("plan" in source) {
      const { next, frame } = await this.author(
        at,
        new Uint8Array(source.plan),
        new Uint8Array(source.group),
      );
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
        authorContextRoot: unbinary(carried.root),
        lineage: carried.lineage,
        witness: carried.witness,
      },
      operations,
    );
    return await materialize.preview(found, at.kind, partial);
  }

  /**
   * The field at the cut `update`'s one group was authored from, and the scalar its text renders
   * at each of `indexes`: the base a replay diffs the handler's write against. It is the root the
   * field published at the newest commit the group's context holds whole, with the context's later
   * groups applied in memory, read as a hosted read reads it (`Arena.cut`). A group whose context
   * reaches below the collection floor is `stale`: no kept root or log stands at its cut, so the
   * field is answered as it stands and the group is judged by its admission alone. A group whose context does not resolve is refused.
   */
  async cut(
    at: At,
    update: ArrayBuffer | undefined,
    shape?: unknown,
  ): Promise<Infer<typeof cutValidator>> {
    const frame = update === undefined ? undefined : Frame.decode(new Uint8Array(update));
    const found = await this.#fields.read(at);
    const structured = at.kind === "doc" || rich(shape);
    if (found === null) {
      const engine = new FieldEngine(frame?.lineage ?? unbinary(await this.#fields.canonical(at)));
      return {
        value: engine.materialize(at.kind, shape),
        ...(structured
          ? {
              structure: {
                table: {},
                placements: {},
                carried: {},
                lineage: buffer(engine.lineage),
              },
            }
          : {}),
      };
    }
    const seen =
      frame === undefined ? await this.#fields.tail(found) : await this.arena.cut(found, frame);
    if (seen === undefined) {
      const [read] = await new Materialize(this.ctx, this.arena).read([
        { ...at, fields: [at.field] },
      ]);
      const values: unknown = read?.values;
      const value =
        typeof values === "object" && values !== null && at.field in values
          ? Reflect.get(values, at.field)
          : null;
      return { value, stale: true };
    }
    const structure = await (
      await View.open(this.ctx, found, seen, this.arena)
    )?.structured(rootKind(at.kind));
    if (structure === undefined)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "A field's arena cannot render the cut a replay stands on.",
      );
    return {
      value: new Materialized(structure.table).project(ROOT, shape),
      ...(structured
        ? {
            structure: {
              ...Structure.wire(structure.table, structure.placements, structure.carried),
              lineage: unbinary(await this.#fields.canonical(found)).slice().buffer,
            },
          }
        : {}),
    };
  }

  /**
   * {@link cut}, or the admission law a carried group's cut refuses it by: the replay settles
   * that refusal, and only a cut its handler reads answers it.
   */
  async prepared(
    at: At,
    update: ArrayBuffer | undefined,
    shape?: unknown,
  ): Promise<{ cut: Infer<typeof cutValidator> } | { refusal: string }> {
    try {
      return { cut: await this.cut(at, update, shape) };
    } catch (error) {
      const data = error instanceof ConvexError ? record(error.data) : undefined;
      const refusal = ADMISSION_CODES.find((code) => code === data?.refusal);
      if (data?.code === "EMBEDDED_INADMISSIBLE" && refusal !== undefined) return { refusal };
      throw error;
    }
  }

  /**
   * The scalar the text renders at each of `indexes` at the cut `update`'s group stands on, as
   * {@link cut} reads that cut, without rendering it.
   */
  async scalars(
    at: At,
    update: ArrayBuffer,
    indexes: readonly number[],
  ): Promise<(ArrayBuffer | null)[]> {
    const found = await this.#fields.read(at);
    const seen =
      found === null
        ? undefined
        : await this.arena.cut(found, Frame.decode(new Uint8Array(update)));
    if (found === null || seen === undefined) return indexes.map(() => null);
    const walk = new Walk(this.ctx, found, seen, this.arena);
    return await Promise.all(
      indexes.map(async (index) => {
        const located = await walk.locate(ROOT, index);
        const scalar = located === null ? undefined : decodeScalarText(located.scalar);
        return scalar === undefined ? null : scalar.slice().buffer;
      }),
    );
  }

  /** The writer and what its next group stands on: the field's clock and its next counter on it. */
  async next(at: At) {
    const found = await this.#fields.read(at);
    if (found && found.kind !== at.kind) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge field kind does not match the active field.",
      );
    }
    if (found?.detached) throw inadmissible("targetNotLive");
    const actor = unbinary(await hostedWriter(at));
    const lineage = unbinary(await this.#fields.canonical(found ?? at));
    const tail = found === null ? undefined : await this.#fields.tail(found);
    const clock =
      found === null ? new Clock(lineage) : await this.#fields.clock(found, tail?.checkpoint);
    const held =
      found === null
        ? undefined
        : await new Nodes(this.ctx, found, clock.paths).run(() => clock.context.trie().get(actor));
    const counter = held === undefined ? 0n : held.counter + 1n;
    return { found, actor, lineage, tail, clock, counter };
  }
}
