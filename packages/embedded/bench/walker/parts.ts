/**
 * {@link SownLaw}, {@link Paged}, {@link Root}: a text's seed read in parts from the component's
 * pages at the root's state, joined and spelled in the seed's format here, against the engine's own
 * encode of the log folded to the root's cursor, byte for byte, at every cut of a text and a rich
 * text typed by one and three writers and of a text one writer types backward and deletes there,
 * some rows refused. Between parts rows are written and folded, some pasting past a page's bound so
 * pages split mid-seed, and a fold that buries makes the next part answer `again`. A part reads at
 * most its allowance's pages and the three documents of its checks, and a seed takes at most one part
 * past the page keys it meets.
 */
import type { Mark, Run } from "../../src/component/sequenced/fragment";
import {
  type Cursor,
  type Header,
  type Part,
  sownHeader,
  sownPart,
} from "../../src/component/sequenced/sown";
import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Writer as Bytes } from "../../src/lib/writer";
import { Fold } from "../../src/sequence/fold/field";
import type { Side } from "../../src/sequence/fold/row";
import { type Id } from "../../src/sequence/id";
import { Writer } from "../../src/sequence/writer";
import { writePath } from "../../src/sequence/op";
import { Writers } from "../../src/sequence/codec";
import { compareStrings } from "../../src/sequence/values";
import { type Scene, Keystrokes } from "./sown";
import type { Paged, Root, Sown as SownLaw } from "../../../../docs/spec/fields/log.yaml";

const FIELD = "sown";
const [SAME, RISE, FALL] = [0, 1, 2] as const;
const ROOM = { bytes: 1, documents: 1, ranges: 1 };
const MOST = ROOM.documents + 1 + 2;
const BURST = 40_000;

const broken = (what: string): never => {
  throw new EmbeddedInvariantError(`parts: ${what}`);
};

const differs = (a: Uint8Array, b: Uint8Array): number | undefined => {
  for (let at = 0; at < Math.max(a.length, b.length); at++) if (a[at] !== b[at]) return at;
  return undefined;
};

interface Scalar {
  readonly id: Id;
  readonly anchor: Id | undefined;
  readonly side: Side;
  readonly shown: boolean;
  readonly glyph: string;
  readonly writer: string;
  readonly counter: number;
  readonly marks: readonly Mark[];
}

interface Seeded {
  readonly writer: string;
  readonly first: number;
  len: number;
  step: number | undefined;
}

/** The seed's bytes spelled from a header and parts. */
class Joined {
  readonly #named = new Map<string, Writer>();

  #writer(hex: string): Writer {
    const held = this.#named.get(hex);
    if (held !== undefined) return held;
    const named = new Writer(Hex.decode(hex) ?? broken("a writer that is not hex"));
    this.#named.set(hex, named);
    return named;
  }

  static #scalars(runs: readonly Run[]): Scalar[] {
    const out: Scalar[] = [];
    for (const run of runs) {
      const glyphs = Array.from(run.text);
      for (let at = 0; at < run.len; at++) {
        const offset = run.down ? run.len - 1 - at : at;
        out.push({
          id: run.first.add(offset),
          anchor: offset === 0 ? run.anchor : run.first.add(offset - 1),
          side: offset === 0 ? run.side : run.down ? "left" : "right",
          shown: !run.dead,
          glyph: glyphs[at] ?? "",
          writer: run.writer,
          counter: run.counter + run.rise * offset,
          marks: run.marks,
        });
      }
    }
    return out;
  }

  spell(header: Header, runs: readonly Run[]): Uint8Array {
    const scalars = Joined.#scalars(runs);
    return Bytes.encode((out) => {
      const ids = new Writers();
      for (const counters of [header.frontier, header.spent]) {
        out.count(counters.length);
        for (const [writer, counter] of counters) {
          ids.writer(out, this.#writer(writer));
          out.count(counter);
        }
      }
      out.count(1);
      writePath(out, [], ids);
      this.#positions(scalars, out, ids);
      this.#text(scalars, out, ids);
    });
  }

  #positions(scalars: readonly Scalar[], out: Bytes, ids: Writers): void {
    const chains: [Scalar, number][] = [];
    const stretches: number[] = [];
    let [showing, stretch] = [true, 0];
    let before: Scalar | undefined;
    for (const scalar of scalars) {
      const last = chains.at(-1);
      if (
        before !== undefined &&
        last !== undefined &&
        scalar.anchor?.equals(before.id) === true &&
        scalar.side === "right" &&
        scalar.id.equals(before.id.add(1))
      )
        last[1] += 1;
      else chains.push([scalar, 1]);
      if (scalar.shown !== showing) {
        stretches.push(stretch);
        [showing, stretch] = [scalar.shown, 0];
      }
      stretch += 1;
      before = scalar;
    }
    stretches.push(stretch);
    out.count(chains.length);
    for (const [{ anchor, side, id }, len] of chains) {
      ids.optId(out, anchor);
      out.byte(side === "left" ? 0 : 1);
      ids.id(out, id);
      out.count(len);
    }
    out.count(stretches.length);
    for (const held of stretches) out.count(held);
  }

  #text(scalars: readonly Scalar[], out: Bytes, ids: Writers): void {
    const live: string[] = [];
    const sown: Seeded[] = [];
    const marks = new Map<
      string,
      { entries: Mark[]; found: Map<string, number>; stretches: [number, number, number][] }
    >();
    let gap = 0;
    for (const scalar of scalars) {
      if (!scalar.shown) {
        gap += 1;
        continue;
      }
      const ordinal = live.length;
      live.push(scalar.glyph);
      const last = sown.at(-1);
      if (last === undefined || !Joined.#takes(last, scalar.writer, scalar.counter, gap))
        sown.push({ writer: scalar.writer, first: scalar.counter, len: 1, step: undefined });
      gap = 0;
      for (const mark of scalar.marks) {
        let marked = marks.get(mark.key);
        if (marked === undefined) {
          marked = { entries: [], found: new Map(), stretches: [] };
          marks.set(mark.key, marked);
        }
        const dot = `${mark.writer}:${mark.counter}:${mark.index}`;
        let held = marked.found.get(dot);
        if (held === undefined) {
          held = marked.entries.length;
          marked.found.set(dot, held);
          marked.entries.push(mark);
        }
        const stretch = marked.stretches.at(-1);
        if (stretch !== undefined && stretch[0] + stretch[1] === ordinal && stretch[2] === held)
          stretch[1] += 1;
        else marked.stretches.push([ordinal, 1, held]);
      }
    }
    out.str(live.join(""));
    out.count(sown.length);
    for (const run of sown) {
      ids.writer(out, this.#writer(run.writer));
      out.count(run.first * 4 + (run.step ?? SAME));
      out.count(run.len);
    }
    out.count(marks.size);
    for (const [key, { entries, stretches }] of [...marks].sort(([a], [b]) =>
      compareStrings(a, b),
    )) {
      out.str(key);
      const order = entries
        .map((_, at) => at)
        .sort((a, b) => Joined.#order(entries[a], entries[b]));
      const rank: number[] = [];
      for (const [at, held] of order.entries()) rank[held] = at;
      out.count(order.length);
      let stamp = 0;
      for (const held of order) {
        const { stamp: at, writer, counter, index, value } = entries[held] ?? broken("an entry");
        out.count(at - stamp);
        stamp = at;
        ids.writer(out, this.#writer(writer));
        out.count(counter);
        out.u32(index);
        out.bool(value !== undefined);
        if (value !== undefined) out.value(value);
      }
      out.count(stretches.length);
      let end = 0;
      for (const [start, len, held] of stretches) {
        out.count(start - end);
        out.count(len);
        out.u32(rank[held] ?? broken("a rank"));
        end = start + len;
      }
    }
  }

  static #order(a: Mark | undefined, b: Mark | undefined): number {
    if (a === undefined || b === undefined) return broken("an entry");
    if (a.stamp !== b.stamp) return a.stamp - b.stamp;
    if (a.writer !== b.writer) return a.writer < b.writer ? -1 : 1;
    if (a.counter !== b.counter) return a.counter - b.counter;
    return a.index - b.index;
  }

  static #takes(run: Seeded, writer: string, counter: number, gap: number): boolean {
    const offset = run.len + gap;
    const at = (step: number): number =>
      step === SAME ? run.first : step === RISE ? run.first + offset : run.first - offset;
    const step =
      run.step === undefined
        ? [SAME, RISE, FALL].find((held) => at(held) === counter)
        : at(run.step) === counter
          ? run.step
          : undefined;
    if (step === undefined || writer !== run.writer) return false;
    run.len = offset + 1;
    run.step = step;
    return true;
  }
}

class Tally {
  cuts = 0;
  seeds = 0;
  equal = 0;
  differing = 0;
  parts = 0;
  read = 0;
  readBytes = 0;
  most = 0;
  looped = 0;
  bursts = 0;
  runs = 0;
  between = 0;
  split = 0;
  below = 0;
  above = 0;
  again = 0;
  buried = 0;
  unasked = 0;
  diverged = 0;
  refused = 0;
  excepted = 0;
  bytes = 0;
  first: string | undefined;
}

/** {@link SownLaw}: the gate. */
export class SownParts {
  static readonly SCENES: readonly Scene[] = [
    { name: "text 1", writers: 1, rich: false, paste: 2_000, refuse: 5 },
    { name: "text 3", writers: 3, rich: false, paste: 40_000, cut: 60, refuse: 5 },
    { name: "rich 1", writers: 1, rich: true, paste: 2_000, refuse: 5 },
    { name: "rich 3", writers: 3, rich: true, paste: 40_000, cut: 60, refuse: 5 },
    { name: "back 1", writers: 1, rich: false, paste: 40_000, refuse: 5, backspace: true },
  ];

  readonly #reference: Fold;
  #applied = 0;
  readonly #joined = new Joined();
  readonly tally = new Tally();

  constructor(readonly typing: Keystrokes) {
    this.#reference = new Fold(typing.kind, Fold.TOP);
  }

  async #settle(): Promise<void> {
    await this.typing.settle();
    for (const { row, refused } of this.typing.log.slice(this.#applied, this.typing.folded))
      if (refused) this.#reference.spend(row.writer, row.counter);
      else this.#reference.apply(row);
    this.#applied = this.typing.folded;
  }

  #header(): Header {
    const root = this.typing.root ?? broken("no root");
    this.tally.excepted += Array.isArray(root.folded) && root.folded.length > 0 ? 1 : 0;
    const header: Header = Reflect.apply(sownHeader, undefined, [root]);
    return header;
  }

  get #keys(): Set<string> {
    const keys = new Set<string>();
    for (const doc of this.typing.store.table("fieldPages").values())
      if (doc.field === FIELD && typeof doc.k === "string") keys.add(doc.k);
    return keys;
  }

  /** One seed read in parts from a header at the current cut, rows written and folded between. */
  async #seed(written: { at: number }, rows: number): Promise<void> {
    const { tally, typing } = this;
    let header = this.#header();
    let expected = this.#reference.encode();
    let runs: Run[] = [];
    let from: Cursor | undefined;
    let met = this.#keys;
    let asked = 0;
    tally.seeds += 1;
    for (;;) {
      for (const k of this.#keys) met.add(k);
      if (++asked > met.size + 1) {
        tally.looped += 1;
        return;
      }
      const { counted } = typing.store;
      const [documents, bytes] = [counted.documents, counted.bytes];
      const part: Part = await typing.store.run(async ({ db }) =>
        Reflect.apply(sownPart, undefined, [db, FIELD, header, from, ROOM]),
      );
      tally.parts += 1;
      tally.read += counted.documents - documents;
      tally.readBytes += counted.bytes - bytes;
      tally.most = Math.max(tally.most, counted.documents - documents);
      const floored = typing.root?.floored;
      const buried = typeof floored === "bigint" && floored > header.floored;
      if (part.kind === "again" || buried) {
        if (part.kind === "again" && buried) tally.again += 1;
        else tally.unasked += 1;
        header = this.#header();
        expected = this.#reference.encode();
        runs = [];
        from = undefined;
        met = this.#keys;
        asked = 0;
        tally.seeds += 1;
        continue;
      }
      if (part.kind === "diverged") {
        tally.diverged += 1;
        return;
      }
      if (part.kind === "gone") return broken("a live field answered gone");
      tally.runs += part.runs.length;
      runs.push(...part.runs);
      if (part.next === undefined) break;
      from = part.next;
      if (written.at < rows && typing.draw.chance(50)) {
        const keys = this.#keys;
        const before = typing.root?.floored;
        if (tally.bursts < 4 && typing.draw.chance(10)) {
          tally.bursts += 1;
          await typing.write(written.at++, rows, BURST);
        } else
          for (let more = 1 + typing.draw.below(3); more > 0 && written.at < rows; more--)
            await typing.write(written.at++, rows);
        await this.#settle();
        tally.between += 1;
        const added = [...this.#keys].filter((k) => !keys.has(k));
        if (added.length > 0) tally.split += 1;
        for (const k of added)
          if (k < from.k) tally.below += 1;
          else tally.above += 1;
        const after = typing.root?.floored;
        if (typeof after === "bigint" && after !== before) tally.buried += 1;
      }
    }
    const joined = this.#joined.spell(header, runs);
    tally.bytes += joined.length;
    const at = differs(joined, expected);
    if (at === undefined) tally.equal += 1;
    else {
      tally.differing += 1;
      tally.first ??= `cut ${tally.cuts}: joined ${joined.length} B, engine ${expected.length} B, first difference at byte ${at}`;
    }
  }

  static async run(rows: number): Promise<{ lines: string[]; held: boolean }> {
    const lines: string[] = [];
    let held = true;
    for (const scene of SownParts.SCENES) {
      const gate = new SownParts(await Keystrokes.open(scene));
      const written = { at: 0 };
      while (written.at < rows) {
        await gate.typing.write(written.at++, rows);
        if (written.at % 4 !== 0 && written.at < rows) continue;
        await gate.#settle();
        gate.tally.cuts += 1;
        await gate.#seed(written, rows);
      }
      const { tally } = gate;
      tally.refused = gate.typing.log.filter(({ refused }) => refused).length;
      const passed =
        tally.differing === 0 &&
        tally.unasked === 0 &&
        tally.looped === 0 &&
        tally.most <= MOST &&
        tally.bursts > 0 &&
        tally.equal > 0 &&
        tally.split > 0 &&
        tally.excepted > 0 &&
        (scene.writers === 1 || tally.again > 0);
      held &&= passed;
      const { first, ...counts } = tally;
      lines.push(
        `parts ${JSON.stringify({ scene: scene.name, rows, held: passed, ...counts, mostBound: MOST, ...(first === undefined ? {} : { first }) })}`,
      );
    }
    return { lines, held };
  }
}
