import { CommitTsPlaceholder } from "convex/values";
import { Value } from "../runtime/value";
import { pendingColumn } from "../storage/types";

/** One collaborative value a device insert seeded its row with. */
export interface Seed {
  readonly field: string;
  readonly value: unknown;
}

/** One value the run seeded a row it inserted with. */
export interface Seeded {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly value: unknown;
}

/**
 * The run's inserted rows, posted by each value they seeded, so a device insert finds the first
 * run row holding every value it seeded without trying each row. A posting names, in run order,
 * the rows holding one field's value under a key exactly Convex's equality gives, so the rows a
 * device insert can take are those of its rarest posting that hold its other values too: found
 * once for each distinct set of seeds and taken from the front. Posting costs each seeded value
 * once, and finding costs, per distinct set of seeds, its rarest posting.
 */
export class Seeds {
  readonly #position = new Map<string, number>();
  readonly #values = new Map<string, unknown>();
  readonly #postings = new Map<string, string[]>();
  readonly #fitting = new Map<string, { readonly ids: string[]; head: number }>();

  constructor(actual: ReadonlyArray<{ table: string; id: string }>, seeded: readonly Seeded[]) {
    actual.forEach(({ id }, at) => this.#position.set(id, at));
    for (const { table, rowId, field, value } of seeded) {
      if (!this.#position.has(rowId)) continue;
      this.#values.set(`${rowId}\u0000${field}`, value);
      const key = Seeds.#posting(table, field, value);
      const posting = this.#postings.get(key);
      if (posting === undefined) this.#postings.set(key, [rowId]);
      else posting.push(rowId);
    }
    const at = (id: string) => this.#position.get(id) ?? 0;
    for (const posting of this.#postings.values())
      posting.sort((left, right) => at(left) - at(right));
  }

  /** The first run row of `table` `used` has not taken that holds every value of `seeds`. */
  first(table: string, seeds: readonly Seed[], used: ReadonlySet<string>): string | undefined {
    const keys = seeds.map(({ field, value }) => Seeds.#posting(table, field, value));
    const named = keys.toSorted().join("\u0001");
    let fitting = this.#fitting.get(named);
    if (fitting === undefined) {
      let rarest: string[] = [];
      for (const [index, key] of keys.entries()) {
        const posting = this.#postings.get(key) ?? [];
        if (index === 0 || posting.length < rarest.length) rarest = posting;
      }
      fitting = { ids: rarest.filter((id) => this.#fits(seeds, id)), head: 0 };
      this.#fitting.set(named, fitting);
    }
    while (fitting.head < fitting.ids.length && used.has(fitting.ids[fitting.head] ?? ""))
      fitting.head += 1;
    for (let at = fitting.head; at < fitting.ids.length; at += 1) {
      const id = fitting.ids[at] ?? "";
      if (!used.has(id)) return id;
    }
    return undefined;
  }

  /** Whether run row `id` holds every value `seeds` names, as Convex compares them. */
  #fits(seeds: readonly Seed[], id: string): boolean {
    return seeds.every((seed) => {
      const key = `${id}\u0000${seed.field}`;
      return this.#values.has(key) && Value.equal(seed.value, this.#values.get(key));
    });
  }

  static #posting(table: string, field: string, value: unknown): string {
    return `${table}\u0000${field}\u0000${Seeds.#key(value)}`;
  }

  /**
   * The key of `value` under Convex's equality (convex-js `compareValues`, through
   * `Value.compare`): its type and value, a float by its IEEE bits so `-0` and `0` part and each
   * NaN is its own, an object by its sorted fields, and every pending commit timestamp one value.
   */
  static #key(value: unknown): string {
    if (value === undefined) return "u";
    if (value === null) return "n";
    switch (typeof value) {
      case "boolean":
        return value ? "t" : "f";
      case "number": {
        const bits = new DataView(new ArrayBuffer(8));
        bits.setFloat64(0, value);
        return `d${bits.getBigUint64(0).toString(16)}`;
      }
      case "bigint":
        return `i${value}`;
      case "string":
        return `s${JSON.stringify(value)}`;
      default:
        break;
    }
    if (value instanceof CommitTsPlaceholder || pendingColumn(value) !== undefined) return "p";
    if (value instanceof ArrayBuffer) return `x${new Uint8Array(value).join(".")}`;
    if (Array.isArray(value)) return `[${value.map((item) => Seeds.#key(item)).join(",")}]`;
    const fields = Value.plain(value);
    if (fields === undefined) return "o";
    return `{${Object.keys(fields)
      .toSorted()
      .map((key) => `${JSON.stringify(key)}:${Seeds.#key(fields[key])}`)
      .join(",")}}`;
  }
}
