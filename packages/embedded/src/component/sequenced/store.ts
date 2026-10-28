import { EmbeddedInvariantError } from "../../lib/error";
import { Writer as Bytes } from "../../lib/writer";
import { FOLD } from "../../sequence/v2/integrate";
import { OrderPage } from "../../sequence/v2/order";
import type { Run } from "../../sequence/v2/run";
import { Key, type Nodes, type Page, Position } from "../../sequence/v2/store";
import type { Roots } from "../../sequence/v2/text";
import { ViewPage } from "../../sequence/v2/view";
import type { Id, MutationCtx, QueryCtx } from "../server";
import { Bytes as Buffers } from "./bytes";
import { type Filed, type Piece, Segments } from "./segments";
import type { Pages } from "../../../../../docs/spec/storage/component/versions.md";

type Table = "orderPages" | "viewPages";

/** A node the engine reached that the store has not fetched: its key, which `fetch` reads. */
export class Missing extends Error {
  constructor(readonly key: Key) {
    super(`sequencer: page ${key.key} not fetched`);
  }
}

/** A row read, by its key: its page, and the row to stamp when a write replaces it. */
interface Held {
  readonly key: Key;
  readonly page: Page;
  /** The row's bytes, which a frame carries as read. */
  readonly data: Uint8Array;
  readonly id: Id<Table>;
  /** Whether the row is the store's own space's, not the space it reads over. */
  readonly own: boolean;
}

/**
 * A text's pages as the engine reads and writes them ({@link Pages}): each node
 * version is a row at its tree position (`orderPages`, `viewPages`), written at the seq `from` of
 * the version that made it and stamped `until` by the one that replaced it. The engine reads and
 * writes synchronously, so a read is served from the rows fetched before it ran (`fetch`, `load`)
 * and a node not fetched is `Missing`, which its caller fetches and runs again; writes and stamps
 * are kept until `flush` commits them. A row is found by its exact key, never by content, so no
 * row is shared between positions and none is collected from under a reader.
 */
export class Store<D extends QueryCtx["db"] = QueryCtx["db"]> implements Nodes {
  /** Rows a retirement entry names at most: well within a document's bound. */
  static readonly #CHUNK = 8192;
  readonly #rows = new Map<string, Held>();
  /** Pages this version wrote, by key, until `flush` inserts them. */
  readonly #written = new Map<string, Page>();
  /** Rows a write of this version replaced, by key, until `flush` retires them. */
  readonly #retired = new Map<string, Key>();
  /** Subtrees this version dropped unloaded, until `flush` retires every row in them. */
  readonly #drops: Key[] = [];
  /** The shared rows and `ids` rows this version replaced, until `flush` journals them. */
  readonly #journal: Id<Table | "ids">[] = [];
  /** How many stored view pages the last `flush` added to the version, less those it retired. */
  pages = 0;
  /** How many stored pages of every tree the last `flush` added to the version, less those it retired. */
  rows = 0;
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
    /**
     * Pages a frame carried, by key, which a read takes without a fetch: a row at a key is
     * written once, so a frame's page is the row's.
     */
    private readonly seeded: ReadonlyMap<string, Page> = new Map(),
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
    const held =
      this.#rows.get(key.key)?.page ?? this.#written.get(key.key) ?? this.seeded.get(key.key);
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
    this.#rows.set(key.key, { key, page, data, id: row._id, own });
    return page;
  }

  /**
   * The row at `position` of the version `version`: the newest there at or below it. A position the
   * version holds was last written at or below it, and a version past it writes only above, so
   * the read meets no batch.
   */
  async at(
    position: Position,
    version: number,
  ): Promise<{ readonly page: Page; readonly key: Key }> {
    const row = await this.db
      .query(Store.#table(position))
      .withIndex("by_field_and_space_and_position_and_from", (q) =>
        q
          .eq("field", this.field)
          .eq("space", this.under ?? this.space)
          .eq("position", Store.#position(position))
          .lte("from", version),
      )
      .order("desc")
      .first();
    if (row === null)
      throw new EmbeddedInvariantError(
        `sequencer: no row at ${position.key} of ${this.field} at ${version}`,
      );
    const key = new Key(position, row.from);
    const held = this.#rows.get(key.key)?.page;
    return { page: held ?? this.#hold(key, row, this.under === undefined), key };
  }

  /** The keys of the nodes a version's tops name. */
  static tops(this: void, roots: Roots): Key[] {
    const out: Key[] = [];
    if (roots.order !== undefined) out.push(roots.order.key);
    if (roots.view?.node.kind === "page") out.push(roots.view.node.key);
    if (roots.marks?.node.kind === "page") out.push(roots.marks.node.key);
    if (roots.starts?.node.kind === "page") out.push(roots.starts.node.key);
    return out;
  }

  /** The keys a page names below it, each once: a group's pages share their stored page's key. */
  static children(this: void, page: Page): Key[] {
    const keys =
      page.tree === "order"
        ? page.body.kind === "branch"
          ? page.body.children.map((child) => child.key)
          : []
        : page.items.flatMap((item) => (item.node.kind === "page" ? [item.node.key] : []));
    return keys.filter((key, at) => at === 0 || keys[at - 1]?.key !== key.key);
  }

  /** Every row read, with its key: its bytes as read. */
  fetched(): (readonly [Key, Uint8Array])[] {
    return [...this.#rows.values()].map(({ key, data }) => [key, data]);
  }

  read(key: Key): Page {
    const page = this.held(key);
    if (page === undefined) throw new Missing(key);
    return page;
  }

  held(key: Key): Page | undefined {
    return this.#rows.get(key.key)?.page ?? this.#written.get(key.key) ?? this.seeded.get(key.key);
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
   * Retire a row this version no longer reaches: the shared tree's are named in the version's
   * retirement entry and never written, so no reader of an older version meets this batch. A fold
   * reads the shared tree it stands on and never changes it; its own rows are its cursor's alone,
   * read by nothing once replaced, so they go.
   */
  async #retire(this: Store<MutationCtx["db"]>, key: Key): Promise<void> {
    const { id, own } = await this.#row(key);
    if (this.under !== undefined) {
      if (!own) return;
      this.writes += 1;
      await this.db.delete(id);
    } else this.#journal.push(id);
  }

  /**
   * Retire the subtree at `key`, which the trees dropped without loading (view pages alone): how
   * many rows it retired.
   */
  async #drop(this: Store<MutationCtx["db"]>, key: Key): Promise<number> {
    if (this.under !== undefined && key.version < FOLD) return 0;
    const page = await this.fetch(key);
    let count = 1;
    for (const child of Store.children(page)) count += await this.#drop(child);
    await this.#retire(key);
    return count;
  }

  /**
   * File the version's changes in `ids`, piece by piece (`Segments.pieces`): at each order
   * leaf page it wrote or replaced, the pieces it holds that the page there before did not are
   * added to their buckets, and the pieces the page held that it no longer does taken out. Each
   * bucket changed is written again as a row of this version, and the row it replaced named in the
   * retirement entry. A segment that grew changes only its last piece. Only the shared tree has an
   * index.
   */
  async #file(
    this: Store<MutationCtx["db"]>,
    before: ReadonlyMap<string, { readonly position: Position; readonly runs: readonly Run[] }>,
    after: ReadonlyMap<string, { readonly position: Position; readonly runs: readonly Run[] }>,
  ): Promise<void> {
    if (this.space !== "") return;
    const pieces = (runs: readonly Run[] | undefined) =>
      Segments.of(runs ?? []).flatMap((segment) => Segments.pieces(segment));
    const named = (piece: Piece) => `${piece.writer}:${piece.level}:${piece.clock}:${piece.len}`;
    // Each bucket changed, by writer, level and bucket: the pieces it gains and loses.
    const buckets = new Map<
      string,
      { readonly piece: Piece; readonly add: Filed[]; readonly remove: Filed[] }
    >();
    const change = (piece: Piece, position: Uint8Array, add: boolean) => {
      const key = `${piece.writer}:${piece.level}:${piece.bucket}`;
      const held = buckets.get(key) ?? { piece, add: [], remove: [] };
      buckets.set(key, held);
      (add ? held.add : held.remove).push({ clock: piece.clock, len: piece.len, position });
    };
    for (const at of new Set([...before.keys(), ...after.keys()])) {
      const position = (after.get(at) ?? before.get(at))?.position;
      if (position === undefined) continue;
      const bytes = Bytes.encode((out) => position.write(out));
      const held = pieces(before.get(at)?.runs);
      const holds = pieces(after.get(at)?.runs);
      const old = new Set(held.map(named));
      const now = new Set(holds.map(named));
      for (const piece of holds) if (!old.has(named(piece))) change(piece, bytes, true);
      for (const piece of held) if (!now.has(named(piece))) change(piece, bytes, false);
    }
    for (const { piece, add, remove } of buckets.values()) {
      const row = await this.db
        .query("ids")
        .withIndex("by_field_and_writer_and_level_and_bucket_and_from", (q) =>
          q
            .eq("field", this.field)
            .eq("writer", piece.writer)
            .eq("level", piece.level)
            .eq("bucket", piece.bucket),
        )
        .order("desc")
        .first();
      const gone = new Set(remove.map((filed) => Store.#filed(filed)));
      const kept = (row === null ? [] : Segments.decode(Buffers.of(row.pieces))).filter(
        (filed) => !gone.has(Store.#filed(filed)),
      );
      const filed = [...kept, ...add].sort((a, b) => a.clock - b.clock);
      this.writes += 1;
      await this.db.insert("ids", {
        field: this.field,
        writer: piece.writer,
        level: piece.level,
        bucket: piece.bucket,
        from: this.version,
        pieces: Buffers.buffer(Segments.encode(filed)),
      });
      if (row !== null) this.#journal.push(row._id);
    }
  }

  static #filed(this: void, filed: Filed): string {
    return `${filed.clock}:${filed.len}:${Array.from(filed.position).join(",")}`;
  }

  /** Insert the rows this version wrote and stamp the rows it replaced or dropped. */
  async flush(this: Store<MutationCtx["db"]>): Promise<void> {
    const db = this.db;
    // The order leaf pages the version replaced and wrote, by position: the moves `ids` files.
    const before = new Map<string, { position: Position; runs: readonly Run[] }>();
    const after = new Map<string, { position: Position; runs: readonly Run[] }>();
    for (const key of this.#retired.values())
      if (this.space === "" && key.position.tree === "order" && key.position.level === 0) {
        const page = await this.fetch(key);
        if (page.tree === "order" && page.body.kind === "leaf")
          before.set(key.position.key, { position: key.position, runs: page.body.runs });
      }
    let views = 0;
    let rows = 0;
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
      rows += 1;
      if (page.tree === "order") {
        if (page.body.kind === "leaf")
          after.set(page.position.key, { position: page.position, runs: page.body.runs });
      } else views += 1;
    }
    for (const key of this.#retired.values()) {
      await this.#retire(key);
      rows -= 1;
      if (key.position.tree !== "order") views -= 1;
    }
    for (const key of this.#drops) {
      const dropped = await this.#drop(key);
      views -= dropped;
      rows -= dropped;
    }
    await this.#file(before, after);
    this.pages = views;
    this.rows = rows;
    // One entry a version, but for one past a document's bound.
    for (let at = 0; at < this.#journal.length; at += Store.#CHUNK) {
      this.writes += 1;
      await db.insert("pageRetirements", {
        field: this.field,
        retiredAt: this.version,
        chunk: at / Store.#CHUNK,
        pages: this.#journal.slice(at, at + Store.#CHUNK),
      });
    }
    this.#journal.length = 0;
    this.#written.clear();
    this.#retired.clear();
    this.#drops.length = 0;
  }
}
