import { Reader } from "../../lib/reader";
import type { Second } from "../../../../../docs/spec/fields/log.yaml";
import { Writers, readNumber } from "../codec";
import type { Id } from "../id";
import { Frontier } from "./frontier";
import { type Op, Row, type Side } from "./row";

type Change =
  | {
      readonly kind: "place";
      readonly left: Id | undefined;
      readonly right: Id | undefined;
      readonly side: Side;
    }
  | { readonly kind: "range"; readonly first: Id; readonly last: Id }
  | { readonly kind: "items"; readonly out: ReadonlySet<number> }
  | { readonly kind: "left" };

/** {@link Second} */
export class Delta {
  private constructor(
    private readonly row: Row,
    private readonly form:
      | { readonly kind: "none" }
      | {
          readonly kind: "differs";
          readonly lowered: ReadonlyMap<number, number>;
          readonly changes: ReadonlyMap<number, Change>;
        },
  ) {}

  static decode(bytes: Uint8Array, row: Row): Delta {
    return Reader.whole(bytes, (reader) => {
      if (reader.tag(2) === 0) return new Delta(row, { kind: "none" });
      const ids = new Writers();
      for (const [writer] of row.frontier.entries) ids.held(writer);
      const lowered = Delta.#places(reader, row.frontier.entries, ([writer, held]) => {
        const counter = readNumber(reader, "a u64 within a safe integer");
        return counter < held && writer.hex !== row.writer.hex
          ? counter
          : reader.refuse("another writer's entry lowered");
      });
      const changes = Delta.#places(reader, row.ops, (op) => Delta.#change(reader, ids, op));
      return new Delta(row, { kind: "differs", lowered, changes });
    });
  }

  static #places<Of, Read>(
    this: void,
    reader: Reader,
    of: readonly Of[],
    read: (one: Of) => Read,
  ): Map<number, Read> {
    const out = new Map<number, Read>();
    const count = reader.count();
    let next = 0;
    for (let entry = 0; entry < count; entry++) {
      const at = next + reader.count();
      const one = of[at];
      if (one === undefined) return reader.refuse("a place its row holds");
      out.set(at, read(one));
      next = at + 1;
    }
    return out;
  }

  static #change(this: void, reader: Reader, ids: Writers, { form }: Op): Change {
    switch (reader.tag(4)) {
      case 0: {
        const change = {
          kind: "place",
          left: ids.readOptId(reader),
          right: ids.readOptId(reader),
          side: reader.tag(2) === 0 ? "left" : "right",
        } as const;
        return form.kind === "insert" || form.kind === "place" || form.kind === "move"
          ? change
          : reader.refuse("an op that takes a place");
      }
      case 1: {
        const change = {
          kind: "range",
          first: ids.readId(reader),
          last: ids.readId(reader),
        } as const;
        return form.kind === "delete" || form.kind === "mark"
          ? change
          : reader.refuse("an op over a range");
      }
      case 2: {
        const items = form.kind === "retract" ? form.items : reader.refuse("a retract");
        const out = Delta.#places(reader, items, () => true);
        return { kind: "items", out: new Set(out.keys()) };
      }
      default:
        return form.kind === "delete" ||
          form.kind === "retract" ||
          form.kind === "move" ||
          form.kind === "unset" ||
          form.kind === "remove" ||
          form.kind === "clear"
          ? { kind: "left" }
          : reader.refuse("an op that only removes or moves");
    }
  }

  /** {@link Second} */
  get derived(): Row | undefined {
    if (this.form.kind === "none") return undefined;
    const { lowered, changes } = this.form;
    const { writer, counter, stamp, frontier, ops } = this.row;
    return new Row(
      writer,
      counter,
      stamp,
      new Frontier(frontier.entries.map(([named, held], at) => [named, lowered.get(at) ?? held])),
      ops.flatMap((op, at) => {
        const change = changes.get(at);
        return change === undefined ? [op] : Delta.#changed(op, change);
      }),
    );
  }

  static #changed(this: void, { path, form }: Op, change: Change): Op[] {
    if (change.kind === "left") return [];
    if (change.kind === "items")
      return form.kind === "retract"
        ? [{ path, form: { ...form, items: form.items.filter((_, at) => !change.out.has(at)) } }]
        : [];
    if (change.kind === "range") {
      const { first, last } = change;
      return form.kind === "delete" || form.kind === "mark"
        ? [{ path, form: { ...form, first, last } }]
        : [];
    }
    const { left, right, side } = change;
    return form.kind === "insert" || form.kind === "place" || form.kind === "move"
      ? [{ path, form: { ...form, left, right, side } }]
      : [];
  }
}
