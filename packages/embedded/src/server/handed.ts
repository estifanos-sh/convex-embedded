import type { Place } from "../component/chunked/heads";
import { DocumentSize } from "../lib/size";
import { Rows } from "../lib/rows";
import type { CrossingArgs, HandedRow } from "./batch";
import { Paged } from "./paged";
import type { Snapshot } from "../../../../docs/spec/fields/log.yaml";

type Named = { readonly table: string; readonly rowId: string };

/** {@link Snapshot} */
export class Handed {
  readonly #places: ReadonlyMap<string, Place>;
  readonly #rows = new Rows<HandedRow>();
  readonly #taken = { places: new Map<string, Place>(), rows: new Rows<HandedRow>() };
  #bytes: number;

  constructor(
    private readonly crossing: CrossingArgs,
    places: readonly Place[] = [],
    rows: readonly HandedRow[] = [],
  ) {
    this.#places = new Map(places.map((place) => [place.field, place]));
    for (const row of rows) this.#rows.set(row.table, row.rowId, row);
    this.#bytes = DocumentSize.value([{ request: { ...crossing, places: [[]], rows: [[]] } }]);
  }

  take(fields: readonly { readonly field: string }[], rows: readonly Named[]): this {
    const { places, rows: taken } = this.#taken;
    for (const { field } of fields) {
      const place = this.#places.get(field);
      if (place === undefined || places.has(field)) continue;
      places.set(field, place);
      this.#bytes += DocumentSize.value(place);
    }
    for (const { table, rowId } of rows) {
      const row = this.#rows.get(table, rowId);
      if (row === undefined || taken.has(table, rowId)) continue;
      taken.set(table, rowId, row);
      this.#bytes += DocumentSize.value(row);
    }
    return this;
  }

  get bytes(): number {
    return this.#bytes;
  }

  get args(): CrossingArgs {
    return {
      ...this.crossing,
      places: Paged.encode([...this.#taken.places.values()]),
      rows: Paged.encode([...this.#taken.rows.entries()].map(([, , row]) => row)),
    };
  }
}
