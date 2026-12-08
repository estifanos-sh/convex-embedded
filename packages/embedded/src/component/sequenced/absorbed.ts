import { type Infer, v } from "convex/values";

import { EmbeddedInvariantError, hostedError } from "../../lib/error";
import { Id } from "../../sequence/id";
import { Row } from "../../sequence/fold/row";
import { Bytes } from "./bytes";
import { Fragment, type Known, type Run } from "./fragment";
import type { Past } from "./log";
import type { Unit } from "./placed";
import { View } from "./view";
import type { Absorbed as AbsorbedLaw, Asked } from "../../../../../docs/spec/fields/log.yaml";
import type { Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";

export const absorbedValidator = () =>
  v.object({
    slot: v.string(),
    after: v.bytes(),
    through: v.bytes(),
    body: v.string(),
    origins: v.array(
      v.object({
        first: v.string(),
        left: v.optional(v.string()),
        right: v.optional(v.string()),
        ts: v.int64(),
        seq: v.number(),
      }),
    ),
    units: v.array(v.object({ row: v.bytes(), index: v.number(), ts: v.int64(), seq: v.number() })),
  });
export type Absorption = Infer<ReturnType<typeof absorbedValidator>>;

export interface Seated {
  readonly run: Run;
  readonly left: Id | undefined;
  readonly right: Id | undefined;
  readonly at: Past;
}

const broken = (what: string) => hostedError("EMBEDDED_INVARIANT", what);

const parsed = (text: string | undefined): Id | undefined => {
  if (text === undefined) return undefined;
  const id = Id.parse(text);
  if (id === undefined) throw broken("an absorbed run names an origin that is not an id");
  return id;
};

const every: Known = () => true;
const none: Known = () => false;

/** {@link AbsorbedLaw} */
export class Absorbed {
  constructor(
    readonly slot: string,
    readonly after: View,
    readonly through: View,
    readonly runs: readonly Seated[],
    readonly units: readonly Unit[],
    private readonly state = new View(),
  ) {}

  static decode(this: void, wire: Absorption): Absorbed {
    const origins = new Map(wire.origins.map((origin) => [origin.first, origin]));
    const runs = Fragment.load([wire.body]).runs.map((run): Seated => {
      const origin = origins.get(run.first.text);
      if (origin === undefined) throw broken("an absorbed run has no origins");
      return {
        run,
        left: parsed(origin.left),
        right: parsed(origin.right),
        at: { ts: origin.ts, seq: origin.seq },
      };
    });
    const units = wire.units.map(({ row: bytes, index, ts, seq }): Unit => {
      const row = Row.decode(Bytes.of(bytes));
      const [op] = row.ops;
      if (op === undefined) throw broken("an absorbed range holds no op");
      return { op, row, index, at: { ts, seq } };
    });
    return new Absorbed(wire.slot, View.decode(wire.after), View.decode(wire.through), runs, units);
  }

  get wire(): Absorption {
    return {
      slot: this.slot,
      after: this.after.bytes,
      through: this.through.bytes,
      body: Fragment.encode(
        this.runs.map(({ run }) => run),
        every,
        none,
      ).body,
      origins: this.runs.map(({ run, left, right, at }) => ({
        first: run.first.text,
        ...(left === undefined ? {} : { left: left.text }),
        ...(right === undefined ? {} : { right: right.text }),
        ts: at.ts,
        seq: at.seq,
      })),
      units: this.units.map(({ row, index, at }) => ({
        row: Bytes.buffer(row.encode()),
        index,
        ts: at.ts,
        seq: at.seq,
      })),
    };
  }

  /** {@link AbsorbedLaw}: a row of `writer` at `counter` whose every slot's runs hold it crosses
   * no further. */
  static covers(
    this: void,
    absorbed: ReadonlyMap<string, { readonly after: View; readonly through: View }>,
    writer: string,
    counter: number,
    slots: readonly string[],
  ): boolean {
    return slots.every((slot) => {
      const held = absorbed.get(slot);
      return (
        held !== undefined &&
        counter > held.after.get(writer) &&
        counter <= held.through.get(writer)
      );
    });
  }

  readonly holds: Known = (writer, counter) =>
    counter > Math.max(this.after.get(writer), this.state.get(writer)) &&
    counter <= this.through.get(writer);

  /** {@link Unwritten}: a row it absorbs that writes its slot and `knows` holds. */
  reached(knows: Known): boolean {
    const first = (writer: string, counter: number, rise: number, len: number): boolean =>
      knows(writer, rise < 0 ? counter + rise * (len - 1) : counter);
    return (
      this.runs.some(
        ({ run }) =>
          first(run.writer, run.counter, run.rise, run.len) ||
          run.deleters.some(({ writer, counter, rise }) => first(writer, counter, rise, run.len)) ||
          run.marks.some(({ writer, counter }) => knows(writer, counter)),
      ) || this.units.some(({ row }) => knows(row.writer.hex, row.counter))
    );
  }

  /** {@link Asked} */
  asked(view: View): void {
    if (this.runs.some(({ run }) => run.dead && Fragment.shows(run, view.knows)))
      throw new EmbeddedInvariantError(
        "a view names a counter between what is shown and a frontier",
      );
  }

  /** {@link AbsorbedLaw} */
  past(state: View): Absorbed {
    const runs = this.runs.flatMap((seated): Seated[] => {
      const run = Fragment.past(seated.run, state.knows);
      if (run === undefined) return [];
      if (run.first.equals(seated.run.first)) return [{ ...seated, run }];
      const [left, right] =
        run.side === "right" ? [run.anchor, seated.right] : [seated.left, run.anchor];
      return [{ run, left, right, at: seated.at }];
    });
    const units = this.units.filter(({ row }) => !state.knows(row.writer.hex, row.counter));
    return new Absorbed(this.slot, this.after, this.through, runs, units, state);
  }
}
