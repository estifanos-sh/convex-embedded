/**
 * G8's engine half for text (architecture v2 §5.3, D12), TypeScript alone since only the deployment
 * stages: a record's delete over 2,000 base runs, offline at an old base, with k = 0, 10², 10³ and
 * 10⁴ items inserted into it concurrently, which it did not see.
 *
 * - Cut equals uncut: the selection expanded (`Text.select`) and taken in seeded slices
 *   (`Text.take`) places the ops and reaches the root its placement at once (`Text.place`) does.
 * - Rebased equals fresh: entries landing after the expansion (inserts inside and between its
 *   intervals, deletes of selected and separating items) are rebased into the intervals
 *   (`Text.rebase`), which must equal the selection expanded again at that head.
 */
import { Hex } from "../../src/lib/digest";
import { Writer as Bytes } from "../../src/lib/writer";
import { Id, Writer } from "../../src/sequence/id";
import { Op } from "../../src/sequence/v2/ops";
import type { Interval } from "../../src/sequence/v2/resolve";
import { Tag } from "../../src/sequence/v2/tag";
import { Text, type TextEdit, type TextOp, type Placing } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";

/** A seeded xorshift draw. */
class Draw {
  #state: number;

  constructor(seed: number) {
    this.#state = seed >>> 0 || 1;
  }

  /** A draw in `0..below`. */
  below(below: number): number {
    let x = this.#state;
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    this.#state = x >>> 0;
    return this.#state % below;
  }
}

const BASE_RUNS = 2_000;

export class Stage {
  readonly text = new Text(0);
  #seq = 0;
  readonly #draw: Draw;

  constructor(seed: number) {
    this.#draw = new Draw(seed);
  }

  /** Apply `op` as the next entry. */
  apply(op: TextOp): void {
    this.#seq += 1;
    this.text.apply(op, new Tag(this.#seq, 0), undefined);
  }

  get seq(): number {
    return this.#seq;
  }

  /** An insert into `text` of `len` scalars by `writer` from `clock`, after a visible item drawn. */
  insert(text: Text, writer: Writer, clock: number, len: number): TextOp {
    const visible = text.order.visible;
    const left = visible === 0 ? undefined : text.order.seekVisible(this.#draw.below(visible));
    return { kind: "insert", left: left?.id, first: new Id(writer, clock), text: "x".repeat(len) };
  }

  /** A delete from `text` of up to `most` visible items from a rank drawn. */
  delete(text: Text, most: number): TextOp | undefined {
    const visible = text.order.visible;
    if (visible === 0) return undefined;
    const from = this.#draw.below(visible);
    const len = 1 + this.#draw.below(Math.min(most, visible - from));
    const first = text.order.seekVisible(from);
    const last = text.order.seekVisible(from + len - 1);
    if (first === undefined || last === undefined) return undefined;
    return { kind: "delete", interval: { first: first.id, last: last.id } };
  }

  draw(below: number): number {
    return this.#draw.below(below);
  }

  static #ops(placed: readonly { readonly op: TextOp }[]): string {
    return Hex.encode(
      Bytes.encode((out) => {
        for (const held of placed) out.raw(new Op(0, { kind: "text", op: held.op }).encode());
      }),
    );
  }

  static #same(a: readonly Interval[], b: readonly Interval[]): boolean {
    return (
      a.length === b.length &&
      a.every((held, at) => {
        const other = b[at];
        return (
          other !== undefined && held.first.equals(other.first) && held.last.equals(other.last)
        );
      })
    );
  }

  /** One gate run at `k` concurrent items: its line, and whether it held. */
  static run(k: number, seed: number): readonly [string, boolean] {
    const stage = new Stage(seed);
    const base = Writer.replica("stage base");
    const record = Writer.replica("stage record");
    let clock = 0;
    for (let at = 0; at < BASE_RUNS; at++) {
      const len = 1 + stage.draw(4);
      stage.apply(stage.insert(stage.text, base, clock, len));
      clock += len;
    }
    const known = stage.seq;
    const order = stage.text.order;
    const first = order.seekVisible(0);
    const last = order.seekVisible(order.visible - 1);
    if (first === undefined || last === undefined) return ["stage: no base", false];
    const edit: TextEdit = { kind: "delete", range: { first: first.id, last: last.id, frame: 0 } };
    const others = [0, 1, 2, 3].map((index) => Writer.replica(`stage other-${index}`));
    const clocks = [0, 0, 0, 0];
    for (let at = 0; at < k; at++) {
      const index = at % others.length;
      stage.apply(stage.insert(stage.text, others[index] as Writer, clocks[index] ?? 0, 1));
      clocks[index] = (clocks[index] ?? 0) + 1;
    }
    const placing: Placing = {
      writer: record,
      base: known,
      pin: known,
      seq: stage.seq + 1,
      own: true,
      names: true,
    };
    // Cut equals uncut.
    const whole = stage.text.clone();
    const once = Stage.#ops(whole.place(edit, placing, { next: 0 }));
    const cut = stage.text.clone();
    const selection = cut.select(edit, placing);
    const intervals = selection.intervals;
    const op = { next: 0 };
    const taken: { readonly op: TextOp }[] = [];
    let slices = 0;
    for (let at = 0; at < intervals.length;) {
      const size = 1 + stage.draw(64);
      for (const placed of cut.take(intervals.slice(at, at + size), placing, op))
        taken.push(placed);
      at += size;
      slices += 1;
    }
    const cutParts =
      (Stage.#ops(taken) === once ? 0 : 1) +
      (Hex.encode(cut.root(new Hashes())) === Hex.encode(whole.root(new Hashes())) ? 0 : 1);
    // Rebased equals fresh.
    const rebased = stage.text.clone();
    let held = rebased.select(edit, placing).intervals;
    const hosted = Writer.deployment();
    let hostedClock = 0;
    let rebaseParts = 0;
    let landed = 0;
    const lands = 200;
    for (let at = 0; at < lands; at++) {
      const drawn =
        stage.draw(3) === 0
          ? stage.delete(rebased, 1 + stage.draw(8))
          : stage.insert(rebased, hosted, hostedClock, 1 + stage.draw(3));
      if (drawn === undefined) continue;
      if (drawn.kind === "insert") hostedClock += drawn.text.length;
      landed += 1;
      rebased.apply(drawn, new Tag(placing.seq + at, 0), undefined);
      held = rebased.rebase(held, drawn, placing);
      const fresh = rebased.clone().select(edit, placing).intervals;
      if (!Stage.#same(held, fresh)) rebaseParts += 1;
    }
    const pass = cutParts === 0 && rebaseParts === 0;
    return [
      `g8 text k=${k} Q=${intervals.length} slices=${slices} cut-parted=${cutParts} landed=${landed} rebased-parted=${rebaseParts} pass=${pass}`,
      pass,
    ];
  }

  static lines(): readonly [string[], boolean] {
    const out: string[] = [];
    let pass = true;
    for (const k of [0, 100, 1_000, 10_000]) {
      const [line, held] = Stage.run(k, 7 + k);
      out.push(line);
      pass &&= held;
    }
    return [out, pass];
  }
}
