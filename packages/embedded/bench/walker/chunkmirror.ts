/**
 * The notes demo's block text and its search copy (`demos/notes/convex/lib/blocks.ts`, `copied`):
 * a rich text and a text, each a field of its own, written by one call that lays its change onto
 * the rich text as it reads it and onto the text through `rebase`. Writers each type one character
 * a round at one position, every write authored over the fields as its writer read them, then the
 * round's records fold in a shuffled order. `aligned`: every writer reads both fields at one cut,
 * and the text must render the rich text's characters in its order, for both fields mint one key
 * from one view (docs/spec/sync/peers.yaml, Indexed). `skewed`: the first writer reads the text
 * one round behind the rich text, as a run reads two fields its device or the deployment folded
 * apart (docs/spec/fields/merge.yaml, Frontier); the seeds whose two fields render apart are
 * counted, not gated, since the same change minted between other neighbours orders against a
 * concurrent insert by its keys alone. `cut` (docs/spec/fields/merge.yaml, Cut): writers read as
 * `aligned` does, and the round's records fold one at a time, the block read at every cut between
 * them: at one cut, both fields holding the same records, the text must render the rich text's
 * characters (gated); lagged, the rich text one record past the text, as a reader holding each
 * field through its own bound reads it, the reads whose fields differ are counted, not gated.
 */
import { copied } from "../../../../demos/notes/convex/lib/blocks";
import { typed } from "../../../../demos/notes/lib/rich";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Chunk } from "../../src/sequence/chunk/codec";
import { type Bound, type Chunks, Fold, type Next, type View } from "../../src/sequence/chunk/fold";
import { Index } from "../../src/sequence/chunk/index";
import { Ids } from "../../src/sequence/chunk/ids";
import { type Inc } from "../../src/sequence/chunk/key";
import { Author } from "../../src/sequence/chunk/author";
import { KeyMaps } from "../../src/sequence/chunk/keymaps";
import { type Op, Row } from "../../src/sequence/chunk/op";
import { Router } from "../../src/sequence/chunk/router";
import { Directory } from "../../src/sequence/chunk/shelves";
import { Slots } from "../../src/sequence/chunk/slots";
import { Text } from "../../src/sequence/chunk/text";
import { Tie } from "../../src/sequence/chunk/tie";
import { Valued } from "../../src/sequence/chunk/valued";
import { Values as MarkValues } from "../../src/sequence/chunk/values";
import type { Kind } from "../../src/sequence/schema";
import { valueField, valueText } from "../../src/sequence/values";
import { Random, TIE } from "./chunk";

const SMALL: Bound = { bytes: 160, chars: 24, runs: Fold.RUNS };
const LARGE: Bound = { bytes: 1 << 20, chars: 1 << 16, runs: Fold.RUNS };

/** Where every writer types: after the first character. */
const AT = 1;

class Store implements Chunks {
  readonly chunks = new Map<Inc, Chunk>();
  readonly valued = new Map<Inc, MarkValues>();

  read(inc: Inc): Chunk {
    const chunk = this.chunks.get(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`mirror: chunk ${inc}`);
    return chunk.clone();
  }

  ids(): Ids {
    throw new EmbeddedInvariantError("mirror: a text holds no index chunk");
  }

  slots(): Slots {
    throw new EmbeddedInvariantError("mirror: a text holds no keyed chunk");
  }

  values(number: Inc): MarkValues {
    const values = this.valued.get(number);
    if (values === undefined) throw new EmbeddedInvariantError(`mirror: value chunk ${number}`);
    return MarkValues.decode(values.encode(), number);
  }
}

/** One field of the block on the deployment, a text or a rich text. */
class Field {
  router = new Router([{ inc: 1, version: 0, chars: 0 }]);
  valued = new Valued();
  readonly store = new Store();
  readonly maps = new KeyMaps();
  readonly next: Next = { inc: 1 };
  version = 1;

  constructor(
    readonly kind: Kind,
    readonly bound: Bound,
  ) {
    this.store.chunks.set(1, new Chunk(1, new Text()));
    if (kind.kind !== "rich") return;
    this.next.inc += 1;
    this.valued = Valued.empty(this.next.inc);
    this.store.valued.set(this.next.inc, new MarkValues(this.next.inc));
  }

  view(): View {
    return {
      router: this.router,
      maps: this.maps,
      chunks: this.router.entries.flatMap((entry) => this.store.chunks.get(entry.inc) ?? []),
      ids: [],
      slots: [],
      values: this.valued.shelves.flatMap((shelf) => this.store.valued.get(shelf.number) ?? []),
    };
  }

  /** The field's characters: a text's value, a rich text's `text`. */
  get text(): string {
    const value = Fold.render(this.kind, { view: () => this.view() });
    return valueText(this.kind.kind === "rich" ? valueField(value, "text") : value);
  }

  /** The ops that take the field as it stands to `value`, read back from their row's bytes. */
  diff(value: string | { text: string; marks: [] }, writer: number, counter: { next: number }) {
    const tie = new Tie(TIE.hi, (TIE.lo ^ Math.imul(writer, 0x9e3779b1)) >>> 0);
    const edited = Fold.diff(
      this.kind,
      { view: () => this.view() },
      value,
      Author.device(writer),
      tie,
      counter,
    );
    const bytes = new Row(edited.flatMap((each) => each.ops)).encode(Row.OWN, TIE);
    return Row.decode(bytes, Row.OWN, TIE).ops;
  }

  fold(records: readonly (readonly [number, readonly Op[]])[]): void {
    const fold = new Fold(
      Fold.content(this.kind),
      this.router.clone(),
      this.maps,
      this.store,
      new Index(),
      Directory.empty(1),
      this.kind,
      this.valued.clone(),
    );
    for (const [own, ops] of records) fold.record(ops, [own]);
    const folded = fold.finish(this.bound, this.next, this.version);
    const entered = new Map(folded.values.map((values) => [values.number, values]));
    const applied = folded.valued.apply(
      folded.counts,
      (number) => entered.get(number) ?? this.store.values(number),
      this.bound,
      this.next,
      this.version,
    );
    for (const number of applied.dropped) this.store.valued.delete(number);
    for (const values of [...entered.values(), ...applied.written])
      this.store.valued.set(values.number, values);
    this.valued = folded.valued;
    for (const chunk of folded.chunks) this.store.chunks.set(chunk.inc, chunk);
    for (const map of folded.maps) {
      this.store.chunks.delete(map.inc);
      this.maps.insert(map);
    }
    this.router = folded.router;
    this.version += 1;
  }
}

interface Config {
  readonly read: "aligned" | "skewed" | "cut";
  readonly bound: "small" | "large";
  readonly writers: number;
}

const CONFIGS: readonly Config[] = [
  { read: "aligned", bound: "small", writers: 2 },
  { read: "aligned", bound: "small", writers: 3 },
  { read: "aligned", bound: "large", writers: 2 },
  { read: "aligned", bound: "large", writers: 3 },
  { read: "skewed", bound: "large", writers: 2 },
  { read: "skewed", bound: "large", writers: 3 },
  { read: "cut", bound: "large", writers: 2 },
  { read: "cut", bound: "large", writers: 3 },
];

const ROUNDS = 40;

interface Typed {
  readonly writer: number;
  readonly rich: readonly Op[];
  readonly text: readonly Op[];
}

/** The reads a `cut` config takes between a round's records: at one cut, and lagged, each with the
 * reads whose two fields render apart. */
interface Cuts {
  one: number;
  oneApart: number;
  lagged: number;
  laggedApart: number;
}

/** One seed's block, both fields rendered once every round folded. */
const typing = (config: Config, seed: number, cuts: Cuts): { rich: string; text: string } => {
  const random = new Random(seed * 7919 + config.writers);
  const bound = config.bound === "small" ? SMALL : LARGE;
  const rich = new Field({ kind: "rich" }, bound);
  const text = new Field({ kind: "text" }, bound);
  const behind = new Field({ kind: "text" }, bound);
  const counters = Array.from({ length: config.writers }, () => ({
    rich: { next: 0 },
    text: { next: 0 },
  }));
  let previous: Typed[] = [];
  for (let round = 0; round < ROUNDS; round++) {
    const records: Typed[] = [];
    const content = { text: rich.text, marks: [] };
    for (const [at, counter] of counters.entries()) {
      const writer = at + 1;
      const read = config.read === "skewed" && at === 0 ? behind : text;
      const letter = String.fromCharCode(97 + ((at * 7 + round) % 26));
      const chars = Array.from(content.text);
      chars.splice(Math.min(AT, chars.length), 0, letter);
      const next = typed(content, content.text, chars.join(""));
      const copy = copied({ seen: {}, content, text: read.text }, next).text;
      if (copy === undefined) throw new EmbeddedInvariantError("mirror: a shared block's copy");
      records.push({
        writer,
        rich: rich.diff({ text: next.text, marks: [] }, writer, counter.rich),
        text: read.diff(copy, writer, counter.text),
      });
    }
    for (let at = records.length - 1; at > 0; at--) {
      const swap = random.below(at + 1);
      const [one, other] = [records[at], records[swap]];
      if (one === undefined || other === undefined) continue;
      [records[at], records[swap]] = [other, one];
    }
    if (config.read === "cut")
      for (const record of records) {
        rich.fold([[record.writer, record.rich]]);
        cuts.lagged += 1;
        if (rich.text !== text.text) cuts.laggedApart += 1;
        text.fold([[record.writer, record.text]]);
        cuts.one += 1;
        if (rich.text !== text.text) cuts.oneApart += 1;
      }
    else {
      rich.fold(records.map((record) => [record.writer, record.rich] as const));
      text.fold(records.map((record) => [record.writer, record.text] as const));
    }
    behind.fold(previous.map((record) => [record.writer, record.text] as const));
    previous = records;
  }
  return { rich: rich.text, text: text.text };
};

export class Mirror {
  /** Prints a line a config; false when a block read at one cut renders its two fields apart, at a
   * round's end or, under `cut`, between its records. */
  static run(this: void, seeds: number): boolean {
    let failed = 0;
    for (const config of CONFIGS) {
      let apart = 0;
      let first: string | null = null;
      const cuts: Cuts = { one: 0, oneApart: 0, lagged: 0, laggedApart: 0 };
      for (let seed = 1; seed <= seeds; seed++) {
        const block = typing(config, seed, cuts);
        if (block.text === block.rich) continue;
        apart += 1;
        first ??= `seed ${seed}: text ${JSON.stringify(block.text)}, rich ${JSON.stringify(block.rich)}`;
      }
      if (config.read !== "skewed") failed += apart + cuts.oneApart;
      process.stdout.write(
        `${JSON.stringify({ mirror: config.read, bound: config.bound, writers: config.writers, rounds: ROUNDS, seeds, apart, first, ...(config.read === "cut" ? cuts : {}) })}\n`,
      );
    }
    return failed === 0;
  }
}
