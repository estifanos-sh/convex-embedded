import { EmbeddedInvariantError } from "../../lib/error";
import type { Kind } from "../../sequence/schema";
import { Aliases } from "../../sequence/v2/aliases";
import { Field } from "../../sequence/v2/field";
import { type Key, type Page, Pages } from "../../sequence/v2/store";
import type { Roots } from "../../sequence/v2/text";
import { Hashes } from "../../sequence/v2/view";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Store } from "./store";
import { Texts, type Walked } from "./texts";
import { Tracks } from "./tracks";

/** A version of a field of any kind but text: its seq, its tops, and every page it reaches. */
export interface Version {
  readonly seq: number;
  readonly tops: Uint8Array;
  /** The stored pages its tops reach, which a read of it takes whole. */
  readonly pages: number;
}

/**
 * A field of any kind but text as the deployment stores it (architecture v2 §5.1): one version a
 * batch, a `versions` row naming its tops (`Field.persist`), over the field's order, view and
 * directory pages, rows written once at their tree position, as a text's are. The field is held
 * whole, within the inline bounds, so a read of a version takes every page it reaches, a level of
 * its trees at a time, and writes no `ids`: nothing looks an id up in it.
 */
export class Kinds<D extends QueryCtx["db"] = QueryCtx["db"]> {
  constructor(
    private readonly db: D,
    private readonly field: string,
    private readonly kind: Kind,
  ) {}

  /** The version a field's head names. */
  static head(this: void, doc: Head): Version {
    if (doc.tops === undefined) throw new EmbeddedInvariantError("sequencer: a field with no tops");
    return { seq: doc.seq, tops: Bytes.of(doc.tops), pages: doc.pages ?? 0 };
  }

  /** The version a `versions` row of a field of any kind but text names. */
  static version(this: void, row: Doc<"versions">): Version {
    if (row.tops === undefined)
      throw new EmbeddedInvariantError(`sequencer: ${row.field}'s version is a text's`);
    return { seq: row.seq, tops: Bytes.of(row.tops), pages: row.pages };
  }

  /**
   * The field `version` holds, read whole: its directory's pages, then the pages of every
   * container its directory names, each tree a level at a time. Its store holds every page it
   * read, so a write stamped past the version replaces them.
   */
  async open(
    version: Version,
    pages?: ReadonlyMap<string, Page>,
  ): Promise<{ readonly field: Field; readonly store: Store<D> }> {
    const { store, roots } = await this.#directory(version, pages);
    await Kinds.#fetch(
      store,
      roots.flatMap((held) => Store.tops(held)),
    );
    return { field: Field.open(this.kind, store, version.tops), store };
  }

  /** A version's store with its directory read, and the roots its directory names. */
  async #directory(
    version: Version,
    pages?: ReadonlyMap<string, Page>,
  ): Promise<{ readonly store: Store<D>; readonly roots: Roots[]; readonly top: Key[] }> {
    const store = new Store(this.db, this.field, "", version.seq, undefined, pages);
    store.indexed = false;
    const directory = Field.directory(version.tops);
    const top = directory === undefined ? [] : [directory];
    await Kinds.#fetch(store, top);
    return { store, roots: Field.roots(store, version.tops), top };
  }

  static async #fetch<D extends QueryCtx["db"]>(
    this: void,
    store: Store<D>,
    keys: readonly Key[],
  ): Promise<void> {
    let level = keys;
    while (level.length > 0) {
      const pages = await Promise.all(level.map((key) => store.fetch(key)));
      level = pages.flatMap(Store.children);
    }
  }

  /**
   * One answer page of a snapshot of `version` (`Texts.snapshot`): its directory's pages, each
   * level-0 one followed by the pages of every container its entries name, or the containers' when
   * its directory is held whole in its tops, as a device stages them before it opens the field
   * from the tops `open` answered. A container's order pages are read through its own aliases, which
   * a reclaim gives every sequence container whole.
   */
  static async snapshot(
    this: void,
    db: QueryCtx["db"],
    field: string,
    version: Version,
    writer: string,
    after: Uint8Array,
  ): Promise<{ pages: Uint8Array[]; next: Uint8Array; done: boolean }> {
    const directory = Field.directory(version.tops);
    const tops =
      directory === undefined
        ? Kinds.#walked(Field.roots(new Store(db, field, "", version.seq), version.tops))
        : [{ key: directory, aliases: Aliases.empty }];
    return await Texts.snapshot(db, field, version.seq, tops, writer, after, Kinds.#below);
  }

  /** Below a level-0 page of the directory, the containers its entries name; else its children. */
  static #below(this: void, above: Walked, page: Page): Walked[] {
    const { tree, level } = above.key.position;
    if (tree !== "directory" || level > 0) return Texts.below(above, page);
    return Kinds.#walked(
      Pages.view(page).items.flatMap((item) =>
        item.node.kind === "leaf" ? (Field.named(item.node.leaf.data) ?? []) : [],
      ),
    );
  }

  static #walked(this: void, roots: readonly Roots[]): Walked[] {
    return roots.flatMap((held) => Store.tops(held).map((key) => ({ key, aliases: held.aliases })));
  }

  /** The root at `doc`'s head, as the batch that wrote its version took it. */
  static async root(this: void, db: QueryCtx["db"], doc: Head): Promise<Uint8Array> {
    const row = await db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", doc.field).eq("seq", doc.seq))
      .unique();
    if (row?.root === undefined)
      throw new EmbeddedInvariantError(`sequencer: no root of ${doc.field} at ${doc.seq}`);
    return Bytes.of(row.root);
  }

  /**
   * Write `field`, opened from a version of `pages` pages through `store`, as the version at `seq`:
   * the pages it changed as rows at `seq`, the rows they replaced journaled, and its `versions`
   * row.
   */
  static async write(
    this: void,
    db: MutationCtx["db"],
    name: string,
    store: Store<MutationCtx["db"]>,
    field: Field,
    seq: number,
    pages: number,
  ): Promise<Version> {
    store.stamp(seq);
    const hashes = new Hashes();
    const tops = field.persist(store, hashes);
    await store.flush();
    const version = { seq, tops, pages: pages + store.rows };
    await db.insert("versions", {
      field: name,
      seq,
      tops: Bytes.buffer(tops),
      root: Bytes.buffer(field.root(hashes)),
      tracks: Tracks.encode({ overrides: [], marks: [] }),
      pages: version.pages,
    });
    return version;
  }
}
