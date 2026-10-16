import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { FOLD } from "../../sequence/v2/integrate";
import { OrderPage } from "../../sequence/v2/order";
import type { Run } from "../../sequence/v2/run";
import { Key, type Nodes, type Page, Position } from "../../sequence/v2/store";
import type { Roots } from "../../sequence/v2/text";
import { ViewPage } from "../../sequence/v2/view";
import type { Id, MutationCtx, QueryCtx } from "../server";
import { Bytes as Buffers } from "./bytes";

type Table = "orderPages" | "viewPages";

/** A node the engine reached that the store has not fetched: its key, which `fetch` reads. */
export class Missing extends Error {
  constructor(readonly key: Key) {
    super(`sequencer: page ${key.key} not fetched`);
  }
}

/** A row read, by its key: its page, and the row to stamp when a write replaces it. */
interface Held {
  readonly page: Page;
  readonly id: Id<Table>;
  /** Whether the row is the store's own space's, not the space it reads over. */
  readonly own: boolean;
}

/**
 * A text's pages as the engine reads and writes them (architecture v2 D13, §8.4): each node
 * version is a row at its tree position (`orderPages`, `viewPages`), written at the seq `from` of
 * the version that made it and stamped `until` by the one that replaced it. The engine reads and
 * writes synchronously, so a read is served from the rows fetched before it ran (`fetch`, `load`)
 * and a node not fetched is `Missing`, which its caller fetches and runs again; writes and stamps
 * are kept until `flush` commits them. A row is found by its exact key, never by content, so no
 * row is shared between positions and none is collected from under a reader.
 */
export class Store<D extends QueryCtx["db"] = QueryCtx["db"]> implements Nodes {
  readonly #rows = new Map<string, Held>();
  /** Pages this version wrote, by key, until `flush` inserts them. */
  readonly #written = new Map<string, Page>();
  /** Rows a write of this version replaced, by key, until `flush` stamps them. */
  readonly #retired = new Map<string, Key>();
  /** Subtrees this version dropped unloaded, until `flush` stamps every row in them. */
  readonly #drops: Key[] = [];
  /** Documents read and written, and bytes read. */
  reads = 0;
  bytes = 0;
  writes = 0;

  constructor(
    private readonly db: D,
    readonly field: string,
    /** The space its writes land in: the shared tree's (`""`), a fold's or a stage's. */
    readonly space: string,
    /**
     * The seq this version is written at: every write's `from` and every stamp's `until`; a fold's
     * is `FOLD` past the counter it folded through.
     */
    private version: number,
    /** The space a fold reads its base's rows from: the shared tree's. */
    private readonly under?: string,
  ) {}

  /** The seq every later write is stamped with. */
  stamp(version: number): void {
    this.version = version;
  }

  static #table(this: void, position: Position): Table {
    return position.tree === "order" ? "orderPages" : "viewPages";
  }

  static #position(this: void, position: Position): ArrayBuffer {
    return Buffers.buffer(Bytes.encode((out) => position.write(out)));
  }

  async #find(space: string, key: Key) {
    return await this.db
      .query(Store.#table(key.position))
      .withIndex("by_field_and_space_and_position_and_from", (q) =>
        q
          .eq("field", this.field)
          .eq("space", space)
          .eq("position", Store.#position(key.position))
          .eq("from", key.version),
      )
      .unique();
  }

  /**
   * Fetch the row `key` names, unless held. A fold writes its rows at `FOLD` and past, so a key below
   * it names a row of the shared tree it reads over.
   */
  async fetch(key: Key): Promise<Page> {
    const held = this.#rows.get(key.key)?.page ?? this.#written.get(key.key);
    if (held !== undefined) return held;
    const under = key.version < FOLD ? this.under : undefined;
    const own = under === undefined;
    const row = await this.#find(under ?? this.space, key);
    if (row === null)
      throw new EmbeddedInvariantError(`sequencer: no page row at ${key.key} of ${this.field}`);
    return this.#hold(key, row, own);
  }

  #hold(key: Key, row: { _id: Id<Table>; data: ArrayBuffer }, own: boolean): Page {
    this.reads += 1;
    this.bytes += row.data.byteLength;
    const data = Buffers.of(row.data);
    const page = key.position.tree === "order" ? OrderPage.decode(data) : ViewPage.decode(data);
    this.#rows.set(key.key, { page, id: row._id, own });
    return page;
  }

  /**
   * Read every row of `space` a version at `seq` holds, `undefined` for its live rows alone, in two
   * index ranges a tree whatever the text's size: the rows no version replaced and those replaced
   * past `seq`, keeping the ones written at or below it. A read of a whole version costs the
   * head's pages and the pages rewritten since, never a range a page.
   */
  async gather(space: string, seq: number | undefined): Promise<void> {
    const own = space === this.space;
    for (const table of ["orderPages", "viewPages"] as const) {
      const ranges = [
        this.db
          .query(table)
          .withIndex("by_field_and_space_and_until", (q) =>
            q.eq("field", this.field).eq("space", space).eq("until", undefined),
          ),
      ];
      if (seq !== undefined)
        ranges.push(
          this.db
            .query(table)
            .withIndex("by_field_and_space_and_until", (q) =>
              q.eq("field", this.field).eq("space", space).gt("until", seq),
            ),
        );
      for (const range of ranges)
        for await (const row of range) {
          if (seq !== undefined && row.from > seq) continue;
          const reader = new Reader(Buffers.of(row.position));
          const key = new Key(Position.read(reader), row.from);
          reader.finish();
          if (!this.#rows.has(key.key)) this.#hold(key, row, own);
        }
    }
  }

  /** The head's row at `position`: the newest there, which no version has replaced. */
  async head(position: Position): Promise<{ readonly page: Page; readonly key: Key }> {
    const row = await this.db
      .query(Store.#table(position))
      .withIndex("by_field_and_space_and_position_and_from", (q) =>
        q.eq("field", this.field).eq("space", this.space).eq("position", Store.#position(position)),
      )
      .order("desc")
      .first();
    if (row === null || row.until !== undefined)
      throw new EmbeddedInvariantError(
        `sequencer: no head row at ${position.key} of ${this.field}`,
      );
    const key = new Key(position, row.from);
    const held = this.#rows.get(key.key)?.page;
    return { page: held ?? this.#hold(key, row, true), key };
  }

  /** The keys of the nodes a version's tops name. */
  static tops(this: void, roots: Roots): Key[] {
    const out: Key[] = [];
    if (roots.order !== undefined) out.push(roots.order.key);
    if (roots.view?.node.kind === "page") out.push(roots.view.node.key);
    return out;
  }

  /** The keys a page names below it. */
  static children(this: void, page: Page): Key[] {
    if (page.tree === "order")
      return page.body.kind === "branch" ? page.body.children.map((child) => child.key) : [];
    return page.items.flatMap((item) => (item.node.kind === "page" ? [item.node.key] : []));
  }

  read(key: Key): Page {
    const page = this.#rows.get(key.key)?.page ?? this.#written.get(key.key);
    if (page === undefined) throw new Missing(key);
    return page;
  }

  write(page: Page): Key {
    const key = new Key(page.position, this.version);
    this.#written.set(key.key, page);
    return key;
  }

  retire(key: Key): void {
    if (key.version === this.version && this.#written.delete(key.key)) return;
    this.#retired.set(key.key, key);
  }

  drop(key: Key): void {
    this.#drops.push(key);
  }

  /** The row `key` names: the one read, or found by its key. */
  async #row(key: Key): Promise<{ id: Id<Table>; own: boolean }> {
    const held = this.#rows.get(key.key);
    if (held !== undefined) return held;
    const under = key.version < FOLD ? this.under : undefined;
    const row = await this.#find(under ?? this.space, key);
    if (row === null)
      throw new EmbeddedInvariantError(`sequencer: no page row at ${key.key} of ${this.field}`);
    return { id: row._id, own: under === undefined };
  }

  /**
   * Stamp a row this version no longer reaches. A fold reads the shared tree it stands on and never
   * changes it; its own rows are its cursor's alone, read by nothing once replaced, so they go.
   */
  async #retire(this: Store<MutationCtx["db"]>, key: Key): Promise<void> {
    const { id, own } = await this.#row(key);
    if (this.under !== undefined && !own) return;
    this.writes += 1;
    if (this.under === undefined) await this.db.patch(id, { until: this.version });
    else await this.db.delete(id);
  }

  /** Retire the subtree at `key`, which the trees dropped without loading. */
  async #drop(this: Store<MutationCtx["db"]>, key: Key, filed: ReadonlySet<string>): Promise<void> {
    if (this.under !== undefined && key.version < FOLD) return;
    const page = await this.fetch(key);
    for (const child of Store.children(page)) await this.#drop(child, filed);
    await this.#retire(key);
    if (!filed.has(key.position.key))
      await this.#file(
        key.position,
        page.tree === "order" && page.body.kind === "leaf" ? page.body.runs : undefined,
        [],
      );
  }

  /**
   * File the head's order leaf at `position` in `ids` (D13): its rows made one a run of `runs`,
   * none once the head holds no leaf there. With the runs the head held there (`held`), only the
   * runs that changed are read and written; without, the position's rows are read. Only the
   * shared tree is the head's.
   */
  async #file(
    this: Store<MutationCtx["db"]>,
    position: Position,
    held: readonly Run[] | undefined,
    runs: readonly Run[],
  ): Promise<void> {
    if (this.space !== "" || position.tree !== "order" || position.level !== 0) return;
    const db = this.db;
    const bytes = Store.#position(position);
    const named = (run: Run) => `${run.first.writer.hex}:${run.first.clock}:${run.len}`;
    const wanted = new Map(runs.map((run) => [named(run), run]));
    if (held === undefined)
      for await (const row of db
        .query("ids")
        .withIndex("by_field_and_position", (q) =>
          q.eq("field", this.field).eq("position", bytes),
        )) {
        const key = `${row.writer}:${row.clock}:${row.len}`;
        if (wanted.has(key)) wanted.delete(key);
        else await db.delete(row._id);
      }
    else {
      const at = Buffers.of(bytes);
      for (const run of held) {
        if (wanted.delete(named(run))) continue;
        // A run another leaf filed since keeps that leaf's row: only this position's goes.
        for await (const row of db
          .query("ids")
          .withIndex("by_field_and_writer_and_clock", (q) =>
            q
              .eq("field", this.field)
              .eq("writer", run.first.writer.hex)
              .eq("clock", run.first.clock),
          ))
          if (row.len === run.len && Store.#same(Buffers.of(row.position), at))
            await db.delete(row._id);
      }
    }
    for (const run of wanted.values())
      await db.insert("ids", {
        field: this.field,
        writer: run.first.writer.hex,
        clock: run.first.clock,
        len: run.len,
        position: bytes,
      });
  }

  static #same(this: void, a: Uint8Array, b: Uint8Array): boolean {
    return a.length === b.length && a.every((byte, at) => byte === b[at]);
  }

  /** Insert the rows this version wrote and stamp the rows it replaced or dropped. */
  async flush(this: Store<MutationCtx["db"]>): Promise<void> {
    const db = this.db;
    const filed = new Set<string>();
    // The head's leaves the version replaced, by position: their runs are what `ids` holds there.
    const replaced = new Map<string, readonly Run[]>();
    for (const key of this.#retired.values()) {
      const page = this.#rows.get(key.key)?.page;
      if (page?.tree === "order" && page.body.kind === "leaf")
        replaced.set(key.position.key, page.body.runs);
    }
    for (const page of this.#written.values()) {
      const data = page.encode();
      this.writes += 1;
      await db.insert(Store.#table(page.position), {
        field: this.field,
        space: this.space,
        position: Store.#position(page.position),
        from: this.version,
        data: Buffers.buffer(data),
      });
      if (this.space === "" && page.tree === "order" && page.body.kind === "leaf") {
        filed.add(page.position.key);
        await this.#file(page.position, replaced.get(page.position.key), page.body.runs);
      }
    }
    for (const key of this.#retired.values()) {
      await this.#retire(key);
      if (!filed.has(key.position.key))
        await this.#file(key.position, replaced.get(key.position.key), []);
    }
    for (const key of this.#drops) await this.#drop(key, filed);
    this.#written.clear();
    this.#retired.clear();
    this.#drops.length = 0;
  }
}
