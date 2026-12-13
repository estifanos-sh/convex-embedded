/**
 * {@link Located}: the compile's positions read by `Ranks` against the whole-text compile it
 * replaced, `Oracle` below, reading every page whole, dead ones too (bench only, never shipped):
 * generated histories of several replica writers, each row resolved both ways at its writer's
 * view, with concurrent inserts at one position, dead runs and pages, unfolded rows, views behind
 * the folded state, long chains from both origins whose walks cross pages both ways, range deletes
 * and marks across pages, and an insert whose right origin hangs off a dead item on a stubbed page.
 * Every row's forms and its rendered text must agree. Then what one write's compile spends,
 * documents, bytes, page parses and units placed, at `n` and `10n`, against main's stubbed
 * whole-text read: an edit between two deep chains, a write of scattered marks over a text of many
 * pages, and a prepend under a heading.
 */
import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { hashValue } from "../../src/lib/hash";
import type { Kind } from "../../src/sequence/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { fold, hosted, compile } from "../../src/component/fields";
import { Field } from "../../src/component/sequenced/field";
import { Fragment, type Known } from "../../src/component/sequenced/fragment";
import { appendLog } from "../../src/component/sequenced/log";
import { Placer, type Unit } from "../../src/component/sequenced/placed";
import { pathSlot } from "../../src/component/sequenced/route";
import type { Ranks } from "../../src/component/sequenced/ranks";
import { Tail } from "../../src/component/sequenced/tail";
import { Tree } from "../../src/component/sequenced/tree";
import { View } from "../../src/component/sequenced/view";
import { Id } from "../../src/sequence/id";
import { Writer } from "../../src/sequence/writer";
import { type Form, type Op, Row, type Side } from "../../src/sequence/fold/row";
import type { MutationCtx } from "../../src/component/server";
import { Counted, Store } from "./store";
import type { Dead, Located } from "../../../../docs/spec/fields/log.yaml";

type Change =
  | { readonly kind: "insert"; readonly rank: number; readonly text: string }
  | { readonly kind: "delete"; readonly rank: number; readonly len: number }
  | {
      readonly kind: "mark";
      readonly from: number;
      readonly to: number;
      readonly key: string;
      readonly value: true | null;
    };

interface Resolver {
  at(rank: number): Promise<Id | undefined>;
  origin(left: Id | undefined): Promise<readonly [Id | undefined, Id | undefined, Side]>;
  put(unit: Omit<Unit, "at">): Promise<void>;
}

/** The whole-text compile `Ranks` replaced: every page read, origins scanned over the fragment. */
class Oracle implements Resolver {
  deadRight = 0;
  spanning = 0;

  constructor(
    private readonly fragment: Fragment,
    private readonly knows: Known,
  ) {}

  #run(id: Id) {
    return this.fragment.runs.find(
      ({ first, len }) =>
        first.writer.hex === id.writer.hex &&
        id.clock >= first.clock &&
        id.clock < first.clock + len,
    );
  }

  async at(rank: number): Promise<Id | undefined> {
    return this.fragment.at(rank, this.knows);
  }

  async origin(left: Id | undefined): Promise<readonly [Id | undefined, Id | undefined, Side]> {
    const right = this.fragment.next(left, this.knows);
    if (right !== undefined && this.#run(right)?.dead === true) this.deadRight += 1;
    if (left === undefined) return [undefined, right, right === undefined ? "right" : "left"];
    const { runs } = this.fragment;
    const from =
      runs.findIndex(
        ({ first, len }) =>
          first.writer.hex === left.writer.hex &&
          left.clock >= first.clock &&
          left.clock < first.clock + len,
      ) + 1;
    const child = runs
      .slice(from)
      .some(
        (run) =>
          this.knows(run.writer, run.counter) && run.side === "right" && left.equals(run.anchor),
      );
    return [left, right, child ? "left" : "right"];
  }

  async put(unit: Omit<Unit, "at">): Promise<void> {
    const { form } = unit.op;
    if (form.kind === "delete" || form.kind === "mark") {
      const [low, high] = [this.#run(form.first)?.page, this.#run(form.last)?.page];
      if (low !== undefined && high !== undefined && low !== high) this.spanning += 1;
    }
    Placer.put(this.fragment, unit);
  }
}

class Sought implements Resolver {
  constructor(private readonly seek: Ranks) {}

  async at(rank: number): Promise<Id | undefined> {
    return await this.seek.at(rank);
  }

  async origin(left: Id | undefined): Promise<readonly [Id | undefined, Id | undefined, Side]> {
    return await this.seek.origin(left);
  }

  async put(unit: Omit<Unit, "at">): Promise<void> {
    await this.seek.put(unit);
  }
}

export class Spent {
  documents = 0;
  bytes = 0;
  parses = 0;
  units = 0;
  scanned = 0;
  readonly tables = new Map<string, number>();
  static #at: Spent | undefined;

  static {
    for (const name of ["at", "next", "splice", "join"]) {
      const method: unknown = Reflect.get(Fragment.prototype, name);
      if (typeof method !== "function") continue;
      Reflect.set(Fragment.prototype, name, function (this: Fragment, ...args: unknown[]) {
        if (Spent.#at !== undefined) Spent.#at.scanned += this.runs.length;
        return Reflect.apply(method, this, args);
      });
    }
    const load = Fragment.load;
    Reflect.set(Fragment, "load", (bodies: readonly string[]) => {
      if (Spent.#at !== undefined) Spent.#at.parses += bodies.length;
      return load(bodies);
    });
    const put = Placer.put;
    Reflect.set(Placer, "put", (...args: Parameters<typeof Placer.put>) => {
      if (Spent.#at !== undefined) Spent.#at.units += 1;
      put(...args);
    });
  }

  async count<T>(store: Store, body: () => Promise<T>): Promise<T> {
    const outer = store.counted;
    store.counted = new Counted();
    Spent.#at = this;
    try {
      return await body();
    } finally {
      Spent.#at = undefined;
      this.documents += store.counted.documents;
      this.bytes += store.counted.bytes;
      for (const [table, bytes] of store.counted.tables)
        this.tables.set(table, (this.tables.get(table) ?? 0) + bytes);
      store.counted = outer;
    }
  }
}

/** {@link Dead}: the oracle reads every page whole, and the walk's page crossings are counted. */
class Walks {
  static ahead = 0;
  static back = 0;
  static #solid = false;

  static {
    const { descend, page } = Tree.prototype;
    Reflect.set(
      Tree.prototype,
      "descend",
      function (this: Tree, ...[want, solid, since]: Parameters<Tree["descend"]>) {
        return Reflect.apply(descend, this, [want, Walks.#solid ? want : solid, since]);
      },
    );
    Reflect.set(Tree.prototype, "page", function (this: Tree, ...args: Parameters<Tree["page"]>) {
      if (args[1]) Walks.back += 1;
      else Walks.ahead += 1;
      return Reflect.apply(page, this, args);
    });
  }

  static async solid<T>(body: () => Promise<T>): Promise<T> {
    Walks.#solid = true;
    try {
      return await body();
    } finally {
      Walks.#solid = false;
    }
  }
}

const KIND: Kind = { kind: "rich" };
const OWNER = { table: "rows", rowId: "rows:1", name: "f" };
const FIELD = "located";
const LETTERS = "abcdefghijklmnopqrstuvwxyz";

class Draw {
  #seed: number;

  constructor(seed: number) {
    this.#seed = seed >>> 0 || 1;
  }

  below(n: number): number {
    this.#seed ^= this.#seed << 13;
    this.#seed ^= this.#seed >>> 17;
    this.#seed ^= this.#seed << 5;
    return n <= 0 ? 0 : (this.#seed >>> 0) % n;
  }

  chance(p: number): boolean {
    return this.below(1_000_000) < p * 1_000_000;
  }

  text(len: number): string {
    let out = "";
    for (let at = 0; at < len; at++) out += LETTERS.charAt(this.below(26));
    return out;
  }
}

const formKey = (form: Form): string =>
  JSON.stringify(form, (_key, value: unknown) => (value instanceof Id ? value.key : value));

interface Author {
  readonly writer: Writer;
  readonly heads: boolean;
  counter: number;
  clock: number;
  step: number;
}

export interface Checked {
  histories: number;
  rows: number;
  changes: number;
  mismatches: number;
  behind: number;
  unfolded: number;
  paged: number;
  dead: number;
  deadPages: number;
  siblings: number;
  deadRight: number;
  spanning: number;
  ahead: number;
  back: number;
  first?: string;
}

const CHECKED = (): Checked => ({
  histories: 0,
  rows: 0,
  changes: 0,
  mismatches: 0,
  behind: 0,
  unfolded: 0,
  paged: 0,
  dead: 0,
  deadPages: 0,
  siblings: 0,
  deadRight: 0,
  spanning: 0,
  ahead: 0,
  back: 0,
});

export class LocatedCheck {
  readonly store = new Store();
  readonly #steps: View[] = [new View()];
  #seq = 0;
  #floorStep = 0;

  static async open(text: string): Promise<LocatedCheck> {
    const check = new LocatedCheck();
    await check.store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        status: { kind: "begun", epoch: "0".repeat(32), first: true },
      });
    });
    const written = { text, marks: [] };
    const digest = hashValue(Domain.PLAIN, written);
    await check.store.run(async (ctx) => {
      const runQuery = async (_ref: unknown, args: unknown) =>
        await Reflect.apply(Reflect.get(compile, "_handler"), compile, [ctx, args]);
      return await Reflect.apply(Reflect.get(hosted, "_handler"), hosted, [
        { ...ctx, runQuery },
        { writes: [{ field: FIELD, owner: OWNER, kind: KIND, written, digest }], bump: [] },
      ]);
    });
    await check.fold();
    check.#steps[0] = await check.store.run(async (ctx, snapshot) => {
      const field = await Field.open(LocatedCheck.db(ctx), FIELD, KIND, snapshot, new Tail());
      return field.shown;
    });
    return check;
  }

  static db(this: void, ctx: object): MutationCtx["db"] {
    return Reflect.get(ctx, "db");
  }

  get now(): number {
    return this.#steps.length - 1;
  }

  get floorStep(): number {
    return this.#floorStep;
  }

  async fold(steps = Number.MAX_SAFE_INTEGER): Promise<void> {
    const floor = await this.#floor();
    for (let more = true, left = steps; more && left > 0; left--) {
      const folded: { readonly more: boolean } = await this.store.run(async (ctx, snapshot) => {
        const field = await Field.open(LocatedCheck.db(ctx), FIELD, KIND, snapshot, new Tail());
        return await Reflect.apply(Reflect.get(fold, "_handler"), fold, [
          ctx,
          {
            table: OWNER.table,
            rowId: OWNER.rowId,
            fields: [
              { name: OWNER.name, kind: KIND, seen: field.digest ?? "", held: { heads: [] } },
            ],
          },
        ]);
      });
      more = folded.more;
    }
    if ((await this.#floor()) !== floor) this.#floorStep = this.now;
  }

  async #floor(): Promise<string> {
    return await this.store.run(async (ctx, snapshot) => {
      const db = LocatedCheck.db(ctx);
      const field = await Field.open(db, FIELD, KIND, snapshot, new Tail());
      return JSON.stringify(field.floor.held);
    });
  }

  view(author: Author, step: number): View {
    const view = (this.#steps[Math.max(step, author.step, this.#floorStep)] ?? new View()).copy;
    view.raise(author.writer.hex, author.counter);
    return view;
  }

  async text(view: View): Promise<string> {
    return await this.store.run(async (ctx, snapshot) => {
      const db = LocatedCheck.db(ctx);
      const field = await Field.open(db, FIELD, KIND, snapshot, new Tail());
      const units = this.#units(await field.rows(view));
      const placing = await field.whole(pathSlot([]), units, view);
      return placing.fragment?.render(view.knows)[0] ?? "";
    });
  }

  #units(rows: readonly { row: Row; ts: bigint; seq: number }[]): Unit[] {
    const slot = pathSlot([]);
    return rows.flatMap(({ row, ts, seq }) =>
      row.ops.flatMap((op, index) =>
        pathSlot(op.path) === slot ? [{ op, row, index, at: { ts, seq } }] : [],
      ),
    );
  }

  async write(
    author: Author,
    view: View,
    changes: readonly Change[],
    checked: Checked,
    meter?: { readonly ranks: Spent; readonly whole: Spent },
  ): Promise<void> {
    const counter = author.counter + 1;
    const known = view.copy;
    known.raise(author.writer.hex, counter);
    const resolved = await this.store.run(async (ctx, snapshot) => {
      const db = LocatedCheck.db(ctx);
      const opened = async () => await Field.open(db, FIELD, KIND, snapshot, new Tail());
      const field = await opened();
      const units = this.#units(await field.rows(view));
      const slot = pathSlot([]);
      if (meter !== undefined) {
        const main = await opened();
        await meter.whole.count(this.store, async () => await main.whole(slot, units, known));
      }
      const whole = await Walks.solid(async () => await field.whole(slot, units, known));
      const fragment = whole.fragment;
      if (fragment === undefined) throw new EmbeddedInvariantError("located: no fragment");
      const before = fragment.render(known.knows)[0];
      const hits = whole.placed[0]?.hits ?? [];
      const anchored = new Map<string, number>();
      for (const run of fragment.runs)
        if (
          run.side === "right" &&
          run.anchor !== undefined &&
          known.knows(run.writer, run.counter)
        )
          anchored.set(run.anchor.key, (anchored.get(run.anchor.key) ?? 0) + 1);
      const shape = {
        behind: field.state.past(known).length > 0,
        unfolded: units.length > 0,
        paged: hits.length > 1,
        dead: fragment.runs.some(({ dead }) => dead),
        deadPages: hits.some(({ n, vis }) => n > 0 && vis === 0),
        siblings: [...anchored.values()].some((count) => count > 1),
      };
      const fresh = await opened();
      const [ahead, back] = [Walks.ahead, Walks.back];
      const seek = await (meter?.ranks ?? new Spent()).count(this.store, async () => {
        const ranked = await fresh.seek(slot, units, known);
        return await this.#resolve(new Sought(ranked), author, counter, view, changes);
      });
      const walked = { ahead: Walks.ahead - ahead, back: Walks.back - back };
      const judge = new Oracle(fragment, known.knows);
      const oracle = await (meter?.whole ?? new Spent()).count(
        this.store,
        async () => await this.#resolve(judge, author, counter, view, changes),
      );
      return { seek, oracle, before, after: fragment.render(known.knows)[0], shape, judge, walked };
    });
    checked.rows += 1;
    checked.changes += changes.length;
    for (const key of ["behind", "unfolded", "paged", "dead", "deadPages", "siblings"] as const)
      if (resolved.shape[key]) checked[key] += 1;
    checked.deadRight += resolved.judge.deadRight;
    checked.spanning += resolved.judge.spanning;
    checked.ahead += resolved.walked.ahead;
    checked.back += resolved.walked.back;
    let expected = resolved.before;
    for (const change of changes)
      if (change.kind === "insert")
        expected = expected.slice(0, change.rank) + change.text + expected.slice(change.rank);
      else if (change.kind === "delete")
        expected = expected.slice(0, change.rank) + expected.slice(change.rank + change.len);
    const forms = (ops: readonly Op[]) => ops.map(({ form }) => formKey(form)).join("\n");
    if (forms(resolved.seek.ops) !== forms(resolved.oracle.ops) || resolved.after !== expected) {
      checked.mismatches += 1;
      checked.first ??= `row ${checked.rows}: seek ${forms(resolved.seek.ops)} oracle ${forms(resolved.oracle.ops)} text ${resolved.after === expected}`;
    }
    author.counter = counter;
    if (!author.heads) author.clock = resolved.oracle.clock;
    author.step = this.now + 1;
    const row = new Row(author.writer, counter, counter, view.frontier, resolved.oracle.ops);
    this.#seq += 1;
    const seq = this.#seq;
    const shown = await this.store.run(async (ctx, snapshot) => {
      const db = LocatedCheck.db(ctx);
      await appendLog(db, FIELD, OWNER, row, seq, { verdict: "rendered" });
      const field = await Field.open(db, FIELD, KIND, snapshot, new Tail());
      const next = field.shown;
      next.raise(author.writer.hex, counter);
      return next;
    });
    this.#steps.push(shown);
  }

  async #resolve(
    resolver: Resolver,
    author: Author,
    counter: number,
    view: View,
    changes: readonly Change[],
  ): Promise<{ ops: Op[]; clock: number }> {
    const ops: Op[] = [];
    const minter = author.heads ? Writer.head(author.writer, counter) : author.writer;
    let clock = author.heads ? 0 : author.clock;
    const row = new Row(author.writer, counter, 0, view.frontier, []);
    for (const change of changes) {
      let form: Form | undefined;
      switch (change.kind) {
        case "insert": {
          const left = change.rank === 0 ? undefined : await resolver.at(change.rank - 1);
          const [origin, right, side] = await resolver.origin(left);
          const first = new Id(minter, clock);
          clock += change.text.length;
          form = { kind: "insert", left: origin, right, side, first, text: change.text };
          break;
        }
        case "delete": {
          const first = await resolver.at(change.rank);
          const last = await resolver.at(change.rank + change.len - 1);
          if (first !== undefined && last !== undefined) form = { kind: "delete", first, last };
          break;
        }
        case "mark": {
          const first = await resolver.at(change.from);
          const last = await resolver.at(change.to - 1);
          if (first !== undefined && last !== undefined)
            form = { kind: "mark", first, last, key: change.key, value: change.value };
          break;
        }
      }
      if (form === undefined) continue;
      const op: Op = { path: [], form };
      await resolver.put({ op, row, index: ops.length });
      ops.push(op);
    }
    return { ops, clock };
  }

  static author(name: string, heads = false): Author {
    return {
      writer: Writer.replica(`located ${name}`),
      heads,
      counter: 0,
      clock: 0,
      step: 0,
    };
  }

  static async history(seed: number, shape: number, checked: Checked): Promise<void> {
    const draw = new Draw(seed);
    const dead = shape === 1;
    const check = await LocatedCheck.open(draw.text(dead ? 70_000 : 200 + draw.below(4_000)));
    const authors = Array.from({ length: 2 + draw.below(3) }, (_, at) =>
      LocatedCheck.author(`${seed}-${at}`, shape === 2 && at % 2 === 0),
    );
    const grave = 20_000 + draw.below(2_000);
    if (dead) {
      const [digger] = authors;
      if (digger !== undefined)
        await check.write(
          digger,
          check.view(digger, check.now),
          [{ kind: "delete", rank: grave, len: 34_000 }],
          checked,
        );
      await check.fold();
      for (const author of authors)
        await check.write(author, check.view(author, check.now), [], checked);
      await check.fold();
      const base = check.now;
      for (const author of authors)
        await check.write(
          author,
          check.view(author, base),
          [{ kind: "insert", rank: grave, text: draw.text(1 + draw.below(3)) }],
          checked,
        );
    }
    if (shape === 3)
      for (const [letter, rank] of [
        ["l", () => 0],
        ["r", (at: number) => 150 * at],
      ] as const)
        for (let at = 0; at < 150; at++) {
          const author = authors[at % 2];
          const text = letter.repeat(150);
          if (author !== undefined)
            await check.#chained(author, [{ kind: "insert", rank: rank(at), text }], checked);
        }
    if (shape === 3) {
      const [first, second] = authors;
      const paste = LETTERS.repeat(631).slice(0, 16_400);
      if (first !== undefined)
        await check.#chained(first, [{ kind: "insert", rank: 0, text: paste }], checked);
      await check.fold();
      for (let at = 0; at < 40; at++) {
        const author = at % 2 === 0 ? first : second;
        if (author !== undefined)
          await check.#chained(author, [{ kind: "insert", rank: 16_400, text: "l" }], checked);
      }
    }
    const steps = dead ? 40 : 30 + draw.below(50);
    let length = (await check.text(check.view(authors[0] ?? LocatedCheck.author(""), 0))).length;
    for (let step = 0; step < steps; step++) {
      if (draw.chance(0.25)) await check.fold(draw.chance(0.5) ? 1 : undefined);
      const burst = draw.chance(dead ? 0.5 : 0.2);
      const rank = dead && draw.chance(0.7) ? grave - draw.below(2) : draw.below(length + 1);
      const base = check.now;
      for (const author of burst ? authors : [authors[draw.below(authors.length)]]) {
        if (author === undefined) continue;
        const view = check.view(author, burst ? base : draw.below(check.now + 1));
        const shown = (await check.text(view)).length;
        const changes: Change[] = [];
        let held = shown;
        for (
          let more = draw.chance(0.08) ? 10 + draw.below(30) : 1 + draw.below(3);
          more > 0;
          more--
        ) {
          const pick = draw.below(10);
          if (burst || pick < 5 || held === 0) {
            const at = burst ? Math.min(rank, held) : draw.below(held + 1);
            const text = draw.text(1 + draw.below(burst ? 3 : draw.chance(0.05) ? 3_000 : 6));
            changes.push({ kind: "insert", rank: at, text });
            held += text.length;
          } else if (pick < 8) {
            const at = draw.below(held);
            const len =
              1 + draw.below(Math.min(held - at, dead ? 12_000 : draw.chance(0.2) ? 2_000 : 20));
            changes.push({ kind: "delete", rank: at, len });
            held -= len;
          } else {
            const from = draw.below(held);
            const to = from + 1 + draw.below(Math.min(held - from, 3_000));
            changes.push({
              kind: "mark",
              from,
              to,
              key: "b",
              value: draw.chance(0.7) ? true : null,
            });
          }
        }
        await check.write(author, view, changes, checked);
        length = held;
      }
      if (dead && step % 8 === 7)
        for (const author of authors)
          await check.write(author, check.view(author, check.now), [], checked);
    }
    checked.histories += 1;
  }

  static async chains(bursts: number): Promise<{ ranks: Spent; whole: Spent }> {
    const check = await LocatedCheck.open("x");
    const checked = CHECKED();
    const [a, b] = [LocatedCheck.author("chain a"), LocatedCheck.author("chain b")];
    for (let at = 0; at < bursts; at++)
      await check.#chained(
        at % 2 === 0 ? a : b,
        [{ kind: "insert", rank: 0, text: "ll" }],
        checked,
      );
    for (let at = 0; at < bursts; at++)
      await check.#chained(
        at % 2 === 0 ? a : b,
        [{ kind: "insert", rank: 2 * at, text: "rr" }],
        checked,
      );
    return await check.#last(a, [{ kind: "insert", rank: 2 * bursts, text: "q" }], checked);
  }

  /** {@link Dead}: an insert whose right origin is a left child of a dead item on a stubbed page. */
  static async buried(marked: boolean, checked: Checked): Promise<{ ranks: Spent; whole: Spent }> {
    const check = await LocatedCheck.open(LETTERS.repeat(2_308).slice(0, 60_000));
    const [a, b] = [LocatedCheck.author("buried a"), LocatedCheck.author("buried b")];
    const text = `R${LETTERS.repeat(770).slice(0, 20_000)}`;
    await check.write(a, check.view(a, check.now), [{ kind: "insert", rank: 1, text }], checked);
    await check.fold();
    const cut: Change = { kind: "delete", rank: 2, len: 45_000 };
    await check.write(a, check.view(a, check.now), [cut], checked);
    await check.fold();
    for (let round = 0; round < 2; round++) {
      for (const author of [a, b])
        await check.write(author, check.view(author, check.now), [], checked);
      await check.fold();
    }
    if (marked) {
      const mark: Change = { kind: "mark", from: 0, to: 4, key: "b", value: true };
      await check.write(b, check.view(b, check.now), [mark], checked);
    }
    const meter = { ranks: new Spent(), whole: new Spent() };
    const insert: Change = { kind: "insert", rank: 1, text: "Q" };
    await check.write(a, check.view(a, check.now), [insert], checked, meter);
    return meter;
  }

  /** {@link Dead}: one write of `k` inserts after a mark over a text of `blocks` stubbed stretches. */
  static async uncovered(blocks: number, k: number): Promise<{ ranks: Spent; whole: Spent }> {
    const size = blocks * 60_000;
    const check = await LocatedCheck.open(LETTERS.repeat(Math.ceil(size / 26)).slice(0, size));
    const [a, b, c] = ["a", "b", "c"].map((name) => LocatedCheck.author(`uncovered ${name}`));
    if (a === undefined || b === undefined || c === undefined) throw new EmbeddedInvariantError("");
    const checked = CHECKED();
    for (let round = 0; round < 4; round++) {
      const scattered = Array.from({ length: 200 }, (_, at) => (at * 9_973 + round * 31) % size);
      const changes = scattered
        .sort((x, y) => y - x)
        .map((rank): Change => ({ kind: "insert", rank, text: "x" }));
      await check.write(a, check.view(a, check.now), changes, checked);
      await check.fold();
    }
    const shown = (await check.text(check.view(a, check.now))).length;
    const cuts = Array.from({ length: blocks }, (_, at): Change => ({
      kind: "delete",
      rank: Math.floor((shown * (blocks - 1 - at)) / blocks) + 5_000,
      len: Math.floor(shown / blocks) - 10_000,
    }));
    await check.write(a, check.view(a, check.now), cuts, checked);
    await check.fold();
    for (let round = 0; round < 2; round++) {
      for (const author of [a, b, c])
        await check.write(author, check.view(author, check.now), [], checked);
      await check.fold();
    }
    const length = (await check.text(check.view(a, check.now))).length;
    const mark: Change = { kind: "mark", from: 0, to: length, key: "b", value: true };
    await check.write(b, check.view(b, check.now), [mark], checked);
    const inserts = Array.from({ length: k }, (_, at): Change => ({
      kind: "insert",
      rank: Math.floor((length * (k - at)) / (k + 1)),
      text: "q",
    }));
    const meter = { ranks: new Spent(), whole: new Spent() };
    await check.write(c, check.view(c, check.now), inserts, checked, meter);
    if (checked.mismatches > 0) throw new EmbeddedInvariantError(`located: ${checked.first ?? ""}`);
    return meter;
  }

  static async marks(count: number): Promise<{ ranks: Spent; whole: Spent }> {
    const draw = new Draw(count);
    const check = await LocatedCheck.open("");
    const checked = CHECKED();
    const author = LocatedCheck.author("marks");
    let length = 0;
    for (let at = 0; at < 1_024; at++) {
      await check.#chained(
        author,
        [{ kind: "insert", rank: draw.below(length + 1), text: draw.text(32) }],
        checked,
      );
      length += 32;
    }
    const changes: Change[] = [];
    for (let at = 0; at < count; at++) {
      const from = draw.below(length - 4);
      changes.push({ kind: "mark", from, to: from + 4, key: "b", value: true });
    }
    return await check.#last(author, changes, checked);
  }

  static async heading(entries: number): Promise<{ ranks: Spent; whole: Spent }> {
    const check = await LocatedCheck.open("Heading\n");
    const checked = CHECKED();
    const author = LocatedCheck.author("heading");
    for (let at = 1; at < entries; at++)
      await check.#chained(author, [{ kind: "insert", rank: 8, text: `item ${at}\n` }], checked);
    return await check.#last(author, [{ kind: "insert", rank: 8, text: "item last\n" }], checked);
  }

  async #last(
    author: Author,
    changes: readonly Change[],
    checked: Checked,
  ): Promise<{ ranks: Spent; whole: Spent }> {
    await this.fold();
    const meter = { ranks: new Spent(), whole: new Spent() };
    await this.write(author, this.view(author, this.now), changes, checked, meter);
    if (checked.mismatches > 0) throw new EmbeddedInvariantError(`located: ${checked.first ?? ""}`);
    return meter;
  }

  async #chained(author: Author, changes: readonly Change[], checked: Checked): Promise<void> {
    if (author.counter % 64 === 63) await this.fold();
    await this.write(author, this.view(author, this.now), changes, checked);
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const checked = CHECKED();
    let half = CHECKED();
    for (let seed = 1; seed <= 24; seed++) {
      await LocatedCheck.history(seed * 7_919, seed % 4, checked);
      if (seed === 12) half = { ...checked };
    }
    const buried = [
      await LocatedCheck.buried(false, checked),
      await LocatedCheck.buried(true, checked),
    ];
    const matched = checked.mismatches === 0 && checked.ahead > 0 && checked.back > 0;
    const lines = [
      `gate ${JSON.stringify({ item: "R2", gate: "located compile matches the whole-text compile (TS)", unit: "rows whose forms or text differ over drawn histories", n: half.histories, m: checked.histories, at: half.mismatches, atM: checked.mismatches, bound: "= 0", pass: half.mismatches === 0 && checked.mismatches === 0 })}`,
      `gate ${JSON.stringify({ item: "R2", gate: "located walks cross a page ahead (TS)", unit: "pages a side walk read on into over drawn histories", n: half.histories, m: checked.histories, at: half.ahead, atM: checked.ahead, bound: "> 0", pass: checked.ahead > 0 })}`,
      `gate ${JSON.stringify({ item: "R2", gate: "located walks cross a page back (TS)", unit: "pages a side walk read back into over drawn histories", n: half.histories, m: checked.histories, at: half.back, atM: checked.back, bound: "> 0", pass: checked.back > 0 })}`,
      `note ${JSON.stringify({ item: "R2", ...checked })}`,
      `note ${JSON.stringify({ item: "R2", buried: buried.map(({ ranks, whole }) => ({ documents: [ranks.documents, whole.documents], bytes: [ranks.bytes, whole.bytes], parses: [ranks.parses, whole.parses] })) })}`,
    ];
    let flat = matched;
    for (const [name, n, m, run] of [
      ["text", 1, 10, (blocks: number) => LocatedCheck.uncovered(blocks, 50)],
      ["inserts", 50, 500, (k: number) => LocatedCheck.uncovered(2, k)],
    ] as const) {
      const [few, many] = [await run(n), await run(m)];
      const per = (spent: Spent, k: number) => Math.round(spent.scanned / k);
      const [kn, km] = name === "inserts" ? [n, m] : [50, 50];
      const [at, atM] = [per(few.ranks, kn), per(many.ranks, km)];
      const whole = [per(few.whole, kn), per(many.whole, km)];
      const pass = at <= (whole[0] ?? 0) && atM <= (whole[1] ?? 0);
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "R2", gate: `located uncovered ${name} runs scanned (TS)`, unit: "fragment runs scanned per insert of one write over stubbed pages", n, m, at, atM, whole, bound: "<= whole", pass })}`,
      );
    }
    for (const [shape, n, run] of [
      ["chains", 200, LocatedCheck.chains],
      ["marks", 20, LocatedCheck.marks],
      ["heading", 100, LocatedCheck.heading],
    ] as const) {
      const [few, many] = [await run(n), await run(10 * n)];
      for (const key of ["documents", "bytes", "parses", "units"] as const) {
        const [at, atM] = [few.ranks[key], many.ranks[key]];
        const main = key !== "units";
        const bound = main ? "<= whole" : "<= 10x";
        const pass = main
          ? at <= few.whole[key] && atM <= many.whole[key]
          : atM <= 10 * Math.max(at, 1);
        flat &&= pass;
        lines.push(
          `gate ${JSON.stringify({ item: "R2", gate: `located ${shape} ${key} (TS)`, unit: `${key} one write's compile reads`, n, m: 10 * n, at, atM, whole: [few.whole[key], many.whole[key]], bound, pass })}`,
        );
      }
    }
    return { lines, flat };
  }
}
