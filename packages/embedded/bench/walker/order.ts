/**
 * The walker's order-independence probe in TypeScript, as `crates/sequence/examples/order.rs` is in
 * Rust: a merge is a function of the event set, so every path that reaches one version shows one
 * content, whatever order its replica learned the events in. Over generated histories (writers
 * often typing into one gap, deleting, replacing, and merging each other's branches or everything
 * at random) it checks, at every step of every writer, its incremental branch against a fresh
 * merge of its version, renders of that version from the heads and back from the writer's new
 * edit, and once every writer has merged everything, a checkout and fresh merges of the same
 * events appended in four other topological orders, ranked by their place in the first.
 */
import { Branch } from "../../src/sequence/branch";
import type { Entries } from "../../src/sequence/history";
import { type Edit, editLength, Log, type Run } from "../../src/sequence/log";
import type { Source } from "../../src/sequence/source";
import { Walker } from "../../src/sequence/walker";

/** The Rust probe's xorshift, so one seed draws one stream in both. */
class Random {
  #state: bigint;

  constructor(seed: number) {
    this.#state = BigInt(Math.max(seed, 1));
  }

  next(): bigint {
    const mask = (1n << 64n) - 1n;
    let value = this.#state;
    value ^= (value << 13n) & mask;
    value ^= value >> 7n;
    value ^= (value << 17n) & mask;
    this.#state = value;
    return value;
  }

  below(bound: number): number {
    return bound === 0 ? 0 : Number(this.next() % BigInt(bound));
  }
}

/** A log in another topological order, ranking each event by its version in the original. */
class Permuted implements Source<string> {
  readonly log = new Log<string>();
  readonly original: number[] = [];

  get entries(): Entries {
    return this.log.entries;
  }

  run(version: number): Run<string> {
    return this.log.run(version);
  }

  ranksBefore(a: number, b: number): boolean {
    return (this.original[a] as number) < (this.original[b] as number);
  }
}

const text = (content: readonly string[]): string => content.join("");

function fresh(log: Source<string>, version: readonly number[]): string {
  const branch = new Branch<string>();
  branch.merge(log, version);
  return text(branch.content.toArray());
}

function render(
  log: Source<string>,
  head: readonly number[],
  content: readonly string[],
  version: readonly number[],
): string | undefined {
  const rendered = Walker.render(log, head, content, { branch: content.length }, version);
  return rendered === undefined ? undefined : text(rendered);
}

/** The original log's events, one a run, appended in a random topological order. */
function permute(log: Log<string>, random: Random): Permuted {
  const next = log.graph.next;
  const parents: number[][] = [];
  log.history.pieces(0, next, (from, to, first) => {
    for (let version = from; version < to; version++)
      parents.push(version === from ? [...first] : [version - 1]);
  });
  const edits: Edit<string>[] = [];
  for (let version = 0; version < next; version++) {
    const run = log.run(version);
    const at = version - run.start;
    const edit = run.edit;
    edits.push(
      edit.kind === "insert"
        ? { kind: "insert", pos: edit.pos + at, content: [edit.content[at] as string] }
        : {
            kind: "delete",
            pos: edit.forward ? edit.pos : edit.pos - at,
            len: 1,
            forward: true,
            content: edit.content[at] === undefined ? [] : [edit.content[at]],
          },
    );
  }
  const children: number[][] = Array.from({ length: next }, () => []);
  parents.forEach((named, version) => {
    for (const parent of named) children[parent]?.push(version);
  });
  const placed: (number | undefined)[] = Array.from({ length: next }, () => undefined);
  const ready = new Set<number>();
  for (let version = 0; version < next; version++)
    if ((parents[version] as number[]).length === 0) ready.add(version);
  const out = new Permuted();
  while (ready.size > 0) {
    const list = [...ready].sort((a, b) => a - b);
    const version = list[random.below(list.length)] as number;
    ready.delete(version);
    const named = (parents[version] as number[]).map((parent) => placed[parent] as number);
    placed[version] = out.log.push(named, edits[version] as Edit<string>);
    out.original.push(version);
    for (const child of children[version] as number[])
      if ((parents[child] as number[]).every((parent) => placed[parent] !== undefined))
        ready.add(child);
  }
  return out;
}

interface Writer {
  branch: Branch<string>;
  cursor: number;
}

/** A writer's next record: a deletion, an insertion, or both at one place. */
function edits(
  writer: Writer,
  random: Random,
  letter: { value: number },
): [Edit<string>[], string[]] {
  const content = writer.branch.content.toArray();
  const len = content.length;
  const pick = random.below(3);
  const gap = pick === 0 ? Math.min(writer.cursor, len) : pick === 1 ? len : random.below(len + 1);
  const shape = random.below(4);
  const out: Edit<string>[] = [];
  if (len > 0 && shape !== 0) {
    const pos = Math.min(gap, len - 1);
    const remove = random.below(Math.min(len - pos, 6)) + 1;
    const removed = content.splice(pos, remove);
    writer.cursor = pos;
    out.push({ kind: "delete", pos, len: remove, forward: true, content: removed });
  }
  if (shape !== 1 || len === 0) {
    const at = Math.min(gap, content.length);
    const count = random.below(4) === 0 ? random.below(12) + 1 : random.below(3) + 1;
    const inserted: string[] = [];
    for (let index = 0; index < count; index++) {
      letter.value++;
      inserted.push(String.fromCharCode(97 + (letter.value % 26)));
    }
    content.splice(at, 0, ...inserted);
    writer.cursor = at + count;
    out.push({ kind: "insert", pos: at, content: inserted });
  }
  return [out, content];
}

/** One history: how many checks passed, or its first failure. */
function history(seed: number, events: number, writers: number): number | string {
  const random = new Random(seed);
  const log = new Log<string>();
  const team: Writer[] = Array.from({ length: writers }, () => ({
    branch: new Branch<string>(),
    cursor: 0,
  }));
  const letter = { value: 0 };
  let checks = 0;
  let step = 0;
  const failure = (
    held: string | undefined,
    expected: string,
    what: string,
  ): string | undefined => {
    checks++;
    return held === expected
      ? undefined
      : `seed ${seed} step ${step}: ${what} ${JSON.stringify(held)}, fresh ${JSON.stringify(expected)}`;
  };
  while (log.graph.next < events) {
    step++;
    const who = random.below(writers);
    const writer = team[who] as Writer;
    const roll = random.below(6);
    if (roll < 2) writer.branch.merge(log, log.graph.heads);
    else if (roll === 2)
      writer.branch.merge(log, (team[random.below(writers)] as Writer).branch.version);
    const version = writer.branch.version;
    const expected = fresh(log, version);
    const heads = log.graph.heads;
    const head = Array.from(fresh(log, heads));
    const failed =
      failure(text(writer.branch.content.toArray()), expected, "incremental") ??
      failure(render(log, heads, head, version), expected, "render from the heads");
    if (failed !== undefined) return failed;
    const [authored, written] = edits(writer, random, letter);
    let parents: readonly number[] = version;
    for (const edit of authored) parents = [log.push(parents, edit) + editLength(edit) - 1];
    if (random.below(2) === 0) {
      writer.branch = new Branch<string>();
      writer.branch.content.insert(0, written);
      writer.branch.version = [...parents];
    } else writer.branch.merge(log, parents);
    const own =
      failure(text(writer.branch.content.toArray()), text(written), "own edit") ??
      failure(render(log, parents, written, version), expected, "render back from the edit");
    if (own !== undefined) return own;
  }
  const heads = log.graph.heads;
  const whole = fresh(log, heads);
  const checkout = Branch.checkout(log, []);
  const ended = failure(text(checkout.content.toArray()), whole, "checkout");
  if (ended !== undefined) return ended;
  for (const writer of team) {
    writer.branch.merge(log, heads);
    const merged = failure(text(writer.branch.content.toArray()), whole, "every writer merged");
    if (merged !== undefined) return merged;
  }
  for (let order = 0; order < 4; order++) {
    const permuted = permute(log, random);
    const again = failure(fresh(permuted, permuted.log.graph.heads), whole, "another order");
    if (again !== undefined) return again;
  }
  return checks;
}

/** Run `count` histories from `first`; answers whether every check passed. */
export function order(first: number, count: number, events: number, most: number): boolean {
  let failed = 0;
  let checks = 0;
  for (let seed = first; seed < first + count; seed++) {
    const result = history(seed, events, 2 + (seed % (Math.max(most, 2) - 1)));
    if (typeof result === "number") checks += result;
    else if (++failed <= 5) process.stdout.write(`${result}\n`);
  }
  process.stdout.write(`${count} histories, ${checks} checks passed, ${failed} failed\n`);
  return failed === 0;
}
