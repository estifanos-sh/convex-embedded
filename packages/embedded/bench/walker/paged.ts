/**
 * The paged tree's differential (`docs/spec/storage/component/trees.md`, Paged): drawn histories
 * of a field of any kind but text typed through the component's path (`walker/composite.ts`,
 * `Kinds3`), every field the deployment opens in part (`Kinds.open`) paired with the same version
 * opened whole (`Field.open`, every page read first), and every call the deployment makes on the
 * part-read field made again on its whole twin, in step: what each answers must match, byte for
 * byte (the edits a placement places, the canonical ops, roots, rendered values and JSON, the
 * rope's edits, drops, frames, tombstones), but for what names page layout (a persist's tops and
 * the page containers its lists are keyed by, which an open in part numbers as it restores). An
 * expiry is held to the overrides and marks it leaves (`frames`), not to its count: the count takes
 * in a writer's own runs at or below its pin (`Order.own`), which stay in a container or sibling
 * list the version never read, and no record reads one (`Integrate` reads those past its base,
 * and a writer's base never falls below its pin). Each version opened also holds its lists to the whole field's, which reads its
 * overrides and marks off every run: what `lists` names for a sibling list equals
 * `Lane.indexed(order)` once its order is whole. A call that signals for a page, a sibling list
 * or a run of keys is not made again on the twin; the work that made it runs again.
 */
import { Reader } from "../../src/lib/reader";
import type { Id } from "../../src/sequence/id";
import { Aliases } from "../../src/sequence/v2/aliases";
import { Field } from "../../src/sequence/v2/field";
import { Mint } from "../../src/sequence/v2/mint";
import { Memory, type Key, type Nodes, type Page } from "../../src/sequence/v2/store";
import { Text } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";
import { EmbeddedUnloadedError } from "../../src/lib/error";
import { Kinds, type Version } from "../../src/component/sequenced/kinds";
import type { Reach } from "../../src/component/sequenced/reach";
import { Missing, Store } from "../../src/component/sequenced/store";
import type { QueryCtx } from "../../src/component/server";
import type { Kind } from "../../src/sequence/schema";
import { Kinds3 } from "./composite";

/** The calls made again on the twin, and how each answer is compared. */
const MIRRORED = {
  place: "exact",
  resolve: "exact",
  apply: "exact",
  root: "exact",
  purge: "exact",
  drops: "exact",
  frames: "frames",
  tombstones: "exact",
  expire: "frames",
  reclaim: "exact",
  value: "exact",
  json: "exact",
  edits: "exact",
  same: "exact",
  sameItem: "exact",
  count: "exact",
  cell: "exact",
  map: "exact",
  set: "exact",
  lists: "lists",
  persist: "none",
} as const;

type Method = keyof typeof MIRRORED;

/** Pages a whole version reads from the store it was fetched into, and what its twin writes. */
class Twin implements Nodes {
  readonly #written = new Memory();

  constructor(private readonly store: Store) {}

  read(key: Key): Page {
    return this.#written.held(key) ?? this.store.read(key);
  }

  held(key: Key): Page | undefined {
    return this.#written.held(key) ?? this.store.held(key);
  }

  write(page: Page): Key {
    return this.#written.write(page);
  }

  retire(): void {}

  drop(): void {}
}

/** Two answers alike: bytes by their bytes, records by their own fields, maps by their entries. */
function alike(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (a instanceof Uint8Array && b instanceof Uint8Array)
    return a.length === b.length && a.every((byte, at) => byte === b[at]);
  if (a instanceof Map && b instanceof Map)
    return (
      a.size === b.size && [...a].every(([key, value]) => b.has(key) && alike(value, b.get(key)))
    );
  if (Array.isArray(a) && Array.isArray(b))
    return a.length === b.length && a.every((value, at) => alike(value, b[at]));
  if (typeof a === "object" && typeof b === "object" && a !== null && b !== null) {
    const keys = Object.keys(a);
    return (
      Object.getPrototypeOf(a) === Object.getPrototypeOf(b) &&
      keys.length === Object.keys(b).length &&
      keys.every((key) => alike(Reflect.get(a, key), Reflect.get(b, key)))
    );
  }
  return Number.isNaN(a) && Number.isNaN(b);
}

/**
 * A field's lists by directory key, each entry's overrides and marks as a set (a version keeps them
 * in the order it met them, a whole read in its order's): no containers.
 */
function listed(bytes: Uint8Array, spans = true): string[] {
  const reader = new Reader(bytes);
  Aliases.read(reader);
  const out: string[] = [];
  for (let count = reader.count(); count > 0; count--) {
    const key = Buffer.from(reader.bytes()).toString("hex");
    const each: string[] = [];
    for (let held = reader.count(); held > 0; held--) {
      reader.u32();
      const [overrides, marks] = Text.readLists(reader);
      each.push(
        [
          ...overrides.map(
            (held) =>
              `o:${held.writer.hex}:${PagedParity.id(held.first)}:${held.under.kind === "after" ? PagedParity.id(held.under.id) : "start"}:${held.placed.seq}.${held.placed.op}:${held.pin}`,
          ),
          ...marks.map(
            (mark) =>
              `m:${mark.writer.hex}:${mark.seq}${spans ? `:${PagedParity.id(mark.first)}-${PagedParity.id(mark.last)}` : ""}`,
          ),
        ]
          .filter((held, at, all) => spans || all.indexOf(held) === at)
          .sort()
          .join("+"),
      );
    }
    out.push(`${key}=${each.join(",")}`);
  }
  reader.finish();
  return out.sort();
}

/** What a run of the differential found. */
interface Found {
  calls: number;
  versions: number;
  /**
   * Lists whose own-authored-delete marks name other spans than the whole read finds, the same
   * marks (writer and seq) otherwise: a version keeps a mark's span as placed, first to last, and
   * `Lane.indexed` reads one a stretch of runs still holding it, which a purge of its ends narrows
   * and a run between them splits.
   */
  spans: number;
  missed: number;
  readonly mismatches: string[];
}

export class PagedParity {
  /** Each field opened in part, by its twin; each twin's pages. */
  readonly #twins = new WeakMap<Field, Field>();
  readonly #nodes = new WeakMap<Field, Twin>();
  #depth = 0;
  readonly found: Found = { calls: 0, versions: 0, spans: 0, missed: 0, mismatches: [] };

  #miss(what: string): void {
    this.found.missed += 1;
    if (this.found.mismatches.length < 20) this.found.mismatches.push(what);
    else this.found.mismatches[19] = `${what} (and more)`;
  }

  /** Read every page of `version` and open it whole. */
  static async whole(
    this: void,
    db: QueryCtx["db"],
    name: string,
    kind: Kind,
    version: Version,
  ): Promise<{ readonly field: Field; readonly nodes: Twin }> {
    const store = new Store(db, name, "", version.seq);
    const walk = async (keys: readonly Key[]): Promise<void> => {
      for (let level = keys; level.length > 0;) {
        const pages = await Promise.all(level.map((key) => store.fetch(key)));
        level = pages.flatMap(Store.children);
      }
    };
    const directory = Field.directory(version.tops);
    await walk(directory === undefined ? [] : [directory]);
    await walk(Field.roots(store, version.tops).flatMap(Store.tops));
    const nodes = new Twin(store);
    return { field: Field.open(kind, nodes, version.tops), nodes };
  }

  /** Pair every field `Kinds.open` opens with its twin, and mirror the calls named above. */
  install(): () => void {
    return PagedParity.#install(this);
  }

  static #install(this: void, parity: PagedParity): () => void {
    const restore: (() => void)[] = [];
    const define = (target: object, name: string, value: unknown): void => {
      const held: unknown = Reflect.get(target, name);
      Object.defineProperty(target, name, { configurable: true, writable: true, value });
      restore.push(() =>
        Object.defineProperty(target, name, { configurable: true, writable: true, value: held }),
      );
    };
    const open = Kinds.prototype.open;
    define(
      Kinds.prototype,
      "open",
      async function (this: Kinds, ...args: Parameters<Kinds["open"]>): Promise<Reach> {
        const reach = await open.apply(this, args);
        const [version] = args;
        const { field, nodes } = await PagedParity.whole(
          Reflect.get(this, "db"),
          Reflect.get(this, "field"),
          Reflect.get(this, "kind"),
          version,
        );
        parity.found.versions += 1;
        parity.#lists(`lists of ${version.seq}`, version.lists, field.lists());
        parity.#twins.set(reach.field, field);
        parity.#nodes.set(field, nodes);
        return reach;
      },
    );
    const clone: (this: Field) => Field = Reflect.get(Field.prototype, "clone");
    define(Field.prototype, "clone", function (this: Field): Field {
      const out = Reflect.apply(clone, this, []);
      const twin = parity.#twins.get(this);
      if (twin !== undefined) {
        const copy = Reflect.apply(clone, twin, []);
        parity.#twins.set(out, copy);
        const nodes = parity.#nodes.get(twin);
        if (nodes !== undefined) parity.#nodes.set(copy, nodes);
      }
      return out;
    });
    for (const name of Object.keys(MIRRORED)) {
      const method: (this: Field, ...args: unknown[]) => unknown = Reflect.get(
        Field.prototype,
        name,
      );
      define(Field.prototype, name, function (this: Field, ...args: unknown[]): unknown {
        const twin = parity.#twins.get(this);
        if (twin === undefined || parity.#depth > 0) return Reflect.apply(method, this, args);
        const again = args.map((arg) =>
          arg instanceof Mint
            ? new Mint(arg.writer, arg.clock)
            : arg instanceof Hashes
              ? new Hashes()
              : arg,
        );
        if (name === "persist") again[0] = parity.#nodes.get(twin);
        parity.#depth += 1;
        let out: unknown;
        try {
          out = Reflect.apply(method, this, args);
        } catch (error) {
          if (error instanceof EmbeddedUnloadedError || error instanceof Missing) throw error;
          parity.found.calls += 1;
          try {
            Reflect.apply(method, twin, again);
            parity.#miss(`${name} threw ${String(error)} in part, nothing whole`);
          } catch (whole) {
            if (String(whole) !== String(error))
              parity.#miss(`${name} threw ${String(error)} in part, ${String(whole)} whole`);
          }
          throw error;
        } finally {
          parity.#depth -= 1;
        }
        parity.#depth += 1;
        try {
          parity.found.calls += 1;
          const whole = Reflect.apply(method, twin, again);
          const kind: (typeof MIRRORED)[Method] = Reflect.get(MIRRORED, name);
          if (kind === "frames") {
            const [mine, theirs] = [PagedParity.#framed(this), PagedParity.#framed(twin)];
            if (!alike(mine, theirs))
              parity.#miss(`${name}: ${mine.join(" ")} | whole ${theirs.join(" ")}`);
          }
          if (kind === "exact" && !alike(out, whole))
            parity.#miss(`${name}: ${PagedParity.#show(out)} | whole ${PagedParity.#show(whole)}`);
          if (kind === "lists" && out instanceof Uint8Array && whole instanceof Uint8Array)
            parity.#lists("lists", out, whole);
        } catch (error) {
          parity.#miss(`${name} threw ${String(error)} whole only`);
        } finally {
          parity.#depth -= 1;
        }
        return out;
      });
    }
    return () => {
      for (const undo of restore.reverse()) undo();
    };
  }

  /**
   * Hold `part`'s lists to `whole`'s: marks whose spans alone differ are counted apart
   * (`Found.spans`), every other difference a mismatch.
   */
  #lists(name: string, part: Uint8Array, whole: Uint8Array): void {
    const [mine, theirs] = [listed(part), listed(whole)];
    if (alike(mine, theirs)) return;
    if (alike(listed(part, false), listed(whole, false))) this.found.spans += 1;
    else this.#miss(`${name}: ${mine.join(" ")} | whole ${theirs.join(" ")}`);
  }

  /** What `frames` names, as a set: its one reader keeps the writers it names. */
  static #framed(this: void, field: Field): string[] {
    const [overrides, marks] = field.frames();
    return [
      ...overrides.map(([writer, pin]) => `o:${writer.hex}:${pin}`),
      ...marks.map((writer) => `m:${writer.hex}`),
    ].sort();
  }

  static id(this: void, id: Id): string {
    return `${id.writer.hex}.${id.clock}`;
  }

  static #show(this: void, value: unknown): string {
    return (
      JSON.stringify(value, (_, held: unknown) =>
        held instanceof Uint8Array ? Buffer.from(held).toString("hex") : held,
      )?.slice(0, 400) ?? String(value)
    );
  }

  /**
   * Type `steps` drawn edits of kind `name` from each seed through the component with the twins
   * installed: the calls compared, the versions opened, the devices' agreement and every
   * mismatch.
   */
  static async run(
    this: void,
    name: string,
    writers: number,
    steps: number,
    every: number,
    seed: number,
    diverge: number,
    reclaim: number,
  ): Promise<Record<string, unknown>> {
    const parity = new PagedParity();
    const undo = parity.install();
    try {
      const run = await Kinds3.run(name, writers, steps, every, seed, diverge, reclaim);
      return {
        ...run,
        calls: parity.found.calls,
        versions: parity.found.versions,
        spans: parity.found.spans,
        missed: parity.found.missed,
        mismatches: parity.found.mismatches,
      };
    } finally {
      undo();
    }
  }
}
