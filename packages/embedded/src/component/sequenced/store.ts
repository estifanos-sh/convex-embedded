import { EmbeddedInvariantError } from "../../lib/error";
import { Writer as Bytes } from "../../lib/writer";
import { FOLD } from "../../sequence/v2/integrate";
import { OrderPage } from "../../sequence/v2/order";
import { Key, type Nodes, type Page, type Position } from "../../sequence/v2/store";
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
  readonly #retired = new Map<string, Id<Table>>();
  /** A fold's own rows a write replaced, which no reader keeps: `flush` deletes them. */
  readonly #dropped = new Map<string, Id<Table>>();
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
    this.reads += 1;
    this.bytes += row.data.byteLength;
    const data = Buffers.of(row.data);
    const page = key.position.tree === "order" ? OrderPage.decode(data) : ViewPage.decode(data);
    this.#rows.set(key.key, { page, id: row._id, own });
    return page;
  }

  /** Fetch every node the tops reach: a whole version, a level of the tree at a time. */
  async load(tops: readonly Key[]): Promise<void> {
    let level = [...tops];
    while (level.length > 0) {
      const pages = await Promise.all(level.map((key) => this.fetch(key)));
      level = pages.flatMap(Store.children);
    }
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
    const held = this.#rows.get(key.key);
    if (held === undefined) throw new Missing(key);
    // A fold reads the shared tree it stands on and never changes it; its own rows are its
    // cursor's alone, read by nothing once replaced.
    if (this.under === undefined) this.#retired.set(key.key, held.id);
    else if (held.own) this.#dropped.set(key.key, held.id);
  }

  /** Insert the rows this version wrote and stamp the rows it replaced. */
  async flush(this: Store<MutationCtx["db"]>): Promise<void> {
    const db = this.db;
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
    }
    for (const id of this.#retired.values()) {
      this.writes += 1;
      await db.patch(id, { until: this.version });
    }
    for (const id of this.#dropped.values()) {
      this.writes += 1;
      await db.delete(id);
    }
    this.#written.clear();
    this.#retired.clear();
    this.#dropped.clear();
  }
}
