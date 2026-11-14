import type { Store } from "./store";

export class Waves {
  reads = 0;
  waves = 0;
  written = 0;
  #nested = 0;
  #queue: (() => void)[] = [];

  constructor(store: Store) {
    const { db } = store;
    const { query, get, insert, patch, replace, delete: remove } = db;
    db.get = this.#counted(get);
    db.query = (table) => {
      const scan = query(table);
      scan.first = this.#counted(scan.first.bind(scan));
      scan.unique = this.#counted(scan.unique.bind(scan));
      scan.collect = this.#counted(scan.collect.bind(scan));
      scan.take = this.#counted(scan.take.bind(scan));
      const iterate = scan[Symbol.asyncIterator].bind(scan);
      scan[Symbol.asyncIterator] = () => {
        const inner = iterate();
        const step = inner.next.bind(inner);
        const first = this.#counted(async () => await step());
        let started = false;
        return Object.assign(inner, {
          next: async () => {
            if (started) return await step();
            started = true;
            return await first();
          },
        });
      };
      return scan;
    };
    db.insert = async (table, value) => {
      this.written += 1;
      return await insert(table, value);
    };
    db.patch = async (table, id, value) => {
      this.written += 1;
      await patch(table, id, value);
    };
    db.replace = async (table, id, value) => {
      this.written += 1;
      await replace(table, id, value);
    };
    db.delete = async (table, id) => {
      this.written += 1;
      await remove(table, id);
    };
  }

  #counted<A extends unknown[], R>(body: (...args: A) => Promise<R>): (...args: A) => Promise<R> {
    return async (...args) => {
      if (this.#nested > 0) return await body(...args);
      this.reads += 1;
      await new Promise<void>((resolve) => {
        this.#queue.push(resolve);
        if (this.#queue.length === 1)
          setImmediate(() => {
            const asked = this.#queue;
            this.#queue = [];
            this.waves += 1;
            for (const turn of asked) turn();
          });
      });
      this.#nested += 1;
      let out: Promise<R>;
      try {
        out = body(...args);
      } finally {
        this.#nested -= 1;
      }
      return await out;
    };
  }
}
