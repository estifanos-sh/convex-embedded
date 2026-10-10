import { Value } from "../runtime/value";

/** One collaborative value a device insert seeded its row with. */
export interface Seed {
  readonly field: string;
  readonly value: unknown;
}

/**
 * The run's rows of one table, indexed by the values they seeded, so a device insert finds the
 * first run row holding every value it seeded without trying each row. A row is filed, per set of
 * fields some device insert seeds, under a key its values over those fields give; values Convex
 * holds equal give one key, so a bucket, kept in run order, holds every row that can hold the
 * seeds, and {@link Seeds.fits} decides each exactly. Filing costs the table's rows once per such
 * set of fields, which the table's declared fields bound.
 */
export class Seeds {
  readonly #rows: readonly string[];
  readonly #values: ReadonlyMap<string, unknown>;
  readonly #buckets = new Map<string, Map<string, { readonly ids: string[]; head: number }>>();

  /** `values` holds each run row's seeded value under `${rowId}\u0000${field}`. */
  constructor(rows: readonly string[], values: ReadonlyMap<string, unknown>) {
    this.#rows = rows;
    this.#values = values;
  }

  /** The first run row `used` has not taken that holds every value of `seeds`, in run order. */
  first(seeds: readonly Seed[], used: ReadonlySet<string>): string | undefined {
    const fields = seeds.map((seed) => seed.field).toSorted();
    const bucket = this.#index(fields).get(Seeds.#key(fields, (field) => Seeds.#of(seeds, field)));
    if (bucket === undefined) return undefined;
    while (bucket.head < bucket.ids.length && used.has(bucket.ids[bucket.head] ?? ""))
      bucket.head += 1;
    for (let at = bucket.head; at < bucket.ids.length; at += 1) {
      const id = bucket.ids[at] ?? "";
      if (!used.has(id) && this.#fits(seeds, id)) return id;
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

  #index(fields: readonly string[]): Map<string, { readonly ids: string[]; head: number }> {
    const named = fields.join("\u0000");
    const found = this.#buckets.get(named);
    if (found !== undefined) return found;
    const index = new Map<string, { readonly ids: string[]; head: number }>();
    for (const id of this.#rows) {
      if (!fields.every((field) => this.#values.has(`${id}\u0000${field}`))) continue;
      const key = Seeds.#key(fields, (field) => this.#values.get(`${id}\u0000${field}`));
      const bucket = index.get(key);
      if (bucket === undefined) index.set(key, { ids: [id], head: 0 });
      else bucket.ids.push(id);
    }
    this.#buckets.set(named, index);
    return index;
  }

  static #of(seeds: readonly Seed[], field: string): unknown {
    return seeds.find((seed) => seed.field === field)?.value;
  }

  static #key(fields: readonly string[], value: (field: string) => unknown): string {
    return fields.map((field) => Seeds.#coarse(value(field))).join("\u0001");
  }

  /**
   * A key equal values share: Convex's equality or coarser (every NaN alike, `-0` as `0`, an
   * object by its sorted defined fields), never finer, so a bucket never misses a row that fits.
   */
  static #coarse(value: unknown): string {
    if (value === undefined) return "u";
    if (value === null) return "n";
    switch (typeof value) {
      case "boolean":
        return value ? "t" : "f";
      case "number":
        return Number.isNaN(value) ? "fNaN" : `f${value === 0 ? 0 : value}`;
      case "bigint":
        return `i${value}`;
      case "string":
        return `s${JSON.stringify(value)}`;
      default:
        break;
    }
    if (value instanceof ArrayBuffer) return `x${new Uint8Array(value).join(".")}`;
    if (Array.isArray(value)) return `[${value.map((item) => Seeds.#coarse(item)).join(",")}]`;
    const fields = Value.plain(value);
    if (fields === undefined) return "p";
    return `{${Object.keys(fields)
      .filter((key) => fields[key] !== undefined)
      .toSorted()
      .map((key) => `${JSON.stringify(key)}:${Seeds.#coarse(fields[key])}`)
      .join(",")}}`;
  }
}
