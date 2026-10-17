import type { StoreBinding } from "../storage/binding";
import type { StoredDoc } from "../storage/types";

const SEP = "\u0000";

/** One point read waiting for its turn's store call. */
interface Waiting {
  resolve: (doc: StoredDoc | undefined) => void;
  reject: (error: unknown) => void;
}

/** The point reads of one table, building the same fields, asked for in one turn of a run. */
interface Asked {
  readonly table: string;
  readonly fields: readonly string[] | undefined;
  readonly ids: string[];
  readonly waiting: Waiting[];
}

/**
 * A run's point reads of the store. The reads a handler asks for before it next awaits (the gets
 * of a `Promise.all`) are read together, from one snapshot, in one store call once the turn's
 * synchronous work ends, so a run reading many rows by id pays the store's call and its decoding
 * once a turn, never once a row.
 */
export class Points {
  readonly #asked = new Map<string, Asked>();

  /**
   * `answered` sees every row one store call answered, of `table`, before any read is handed its
   * row; a run's handler reads them, so its fields are built `early` (`DocSurface.read`).
   */
  constructor(
    private readonly store: Pick<StoreBinding, "doc">,
    private readonly answered?: (table: string, docs: readonly (StoredDoc | undefined)[]) => void,
    private readonly early = false,
  ) {}

  /** The row of `table` that `id` names with the collaborative `fields` built, once read. */
  read(
    table: string,
    id: string,
    fields: readonly string[] | undefined,
  ): Promise<StoredDoc | undefined> {
    const key = fields === undefined ? table : `${table}${SEP}${SEP}${fields.join(SEP)}`;
    let asked = this.#asked.get(key);
    if (asked === undefined) {
      const turn: Asked = { table, fields, ids: [], waiting: [] };
      this.#asked.set(key, (asked = turn));
      queueMicrotask(() => this.#answer(key, turn));
    }
    const { ids, waiting } = asked;
    ids.push(id);
    return new Promise((resolve, reject) => {
      waiting.push({ resolve, reject });
    });
  }

  #answer(key: string, asked: Asked): void {
    this.#asked.delete(key);
    const { table, fields, ids, waiting } = asked;
    try {
      const docs = this.store.doc.read(table, ids, fields, this.early);
      this.answered?.(table, docs);
      for (const [index, read] of waiting.entries()) read.resolve(docs[index]);
    } catch (error) {
      for (const read of waiting) read.reject(error);
    }
  }
}
