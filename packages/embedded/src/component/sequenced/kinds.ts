import { EmbeddedInvariantError } from "../../lib/error";
import type { Kind } from "../../sequence/schema";
import { Aliases } from "../../sequence/v2/aliases";
import { Field } from "../../sequence/v2/field";
import { FOLD } from "../../sequence/v2/integrate";
import { type Key, type Page, Pages } from "../../sequence/v2/store";
import type { Roots } from "../../sequence/v2/text";
import { Hashes } from "../../sequence/v2/view";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Ids } from "./ids";
import { Reach } from "./reach";
import { type Count, Store } from "./store";
import { Texts, type Walked } from "./texts";
import type { Directory } from "../../../../../docs/spec/storage/component/trees.md";
import type { Immutable } from "../../../../../docs/spec/storage/component/versions.md";
import type { Carried } from "../../../../../docs/spec/storage/component/heads.md";

/**
 * A version of a field of any kind but text: its seq, its tops, the lists beside them
 * (`Field.lists`), and every page it reaches.
 */
export interface Version {
  readonly seq: number;
  readonly tops: Uint8Array;
  readonly lists: Uint8Array;
  /** The stored pages its tops reach, which a read of it takes whole. */
  readonly pages: number;
  readonly bytes: number;
}

/**
 * A field of any kind but text as the deployment stores it ({@link Directory}, {@link Immutable}): one version a
 * batch, a `versions` row naming its tops (`Field.persist`) and the overrides and marks of its
 * history containers beside them (`Field.lists`), over the field's order, view and directory
 * pages, rows written once at their tree position and its order leaves filed in `ids`, as a
 * text's are. A version is opened in part (`Field.lazy`, `Reach`): a read takes the pages its steps
 * touch.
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
    return {
      seq: doc.seq,
      tops: Bytes.of(doc.tops),
      lists: doc.lists === undefined ? Kinds.#unlisted : Bytes.of(doc.lists),
      pages: doc.pages ?? 0,
      bytes: doc.bytes ?? 0,
    };
  }

  /** The version a `versions` row of a field of any kind but text names. */
  static version(this: void, row: Doc<"versions">): Version {
    if (row.tops === undefined)
      throw new EmbeddedInvariantError(`sequencer: ${row.field}'s version is a text's`);
    return {
      seq: row.seq,
      tops: Bytes.of(row.tops),
      lists: row.lists === undefined ? Kinds.#unlisted : Bytes.of(row.lists),
      pages: row.pages,
      bytes: row.bytes ?? 0,
    };
  }

  static empty(
    this: void,
    db: MutationCtx["db"],
    field: string,
    kind: Kind,
  ): Reach<MutationCtx["db"]> {
    const store = new Store(db, field, "", 0, undefined, undefined, false);
    return new Reach(store, new Ids(store, 0), new Field(kind));
  }

  /** No reclaims and no history container: a field's lists before its first version. */
  static readonly #unlisted = new Uint8Array([0, 0]);

  /**
   * The field `version` holds, opened in part through `store` (the shared tree's, or a fold's
   * space over it): no page read but those `pages` carries, unless `views`, when its directory's
   * and every container's view pages are read whole first, a level of each tree at a time, and
   * its orders in part but for a fold's own pages, read whole: no `ids` row places what a fold
   * minted.
   */
  async open(
    version: Version,
    pages?: ReadonlyMap<string, Page>,
    views = false,
    store = new Store(this.db, this.field, "", version.seq, undefined, pages),
  ): Promise<Reach<D>> {
    const ids = new Ids(store, version.seq);
    if (views) {
      const directory = Field.directory(version.tops);
      await Kinds.#fetch(store, directory === undefined ? [] : [directory]);
      const tops = Field.roots(store, version.tops).flatMap((held) => Store.tops(held));
      await Kinds.#fetch(
        store,
        tops.filter((key) => key.position.tree !== "order"),
      );
      const own = (key: Key): boolean => key.position.tree === "order" && key.version >= FOLD;
      await Kinds.#fetch(store, tops.filter(own), own);
    }
    return new Reach(store, ids, Field.lazy(this.kind, store, version.tops, version.lists, ids));
  }

  static async #fetch<D extends QueryCtx["db"]>(
    this: void,
    store: Store<D>,
    keys: readonly Key[],
    below: (key: Key) => boolean = () => true,
  ): Promise<void> {
    let level = keys;
    while (level.length > 0) {
      const pages = await Promise.all(level.map((key) => store.fetch(key)));
      level = pages.flatMap(Store.children).filter(below);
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
    version: Pick<Version, "seq" | "tops">,
    writer: string,
    after: Uint8Array,
    store = new Store(db, field, "", version.seq),
  ): Promise<{ pages: Uint8Array[]; next: Uint8Array; done: boolean }> {
    const tops = Kinds.#tops(store, version.tops);
    return await Texts.snapshot(db, field, version.seq, tops, writer, after, Kinds.#below, store);
  }

  static #tops<D extends QueryCtx["db"]>(this: void, store: Store<D>, tops: Uint8Array): Walked[] {
    const directory = Field.directory(tops);
    return directory === undefined
      ? Kinds.#walked(Field.roots(store, tops))
      : [{ key: directory, aliases: Aliases.empty }];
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
  static root(this: void, doc: Head): Uint8Array {
    if (doc.root === undefined)
      throw new EmbeddedInvariantError(`sequencer: no root of ${doc.field} at ${doc.seq}`);
    return Bytes.of(doc.root);
  }

  /**
   * Write the field `reach` holds, opened from a version of `pages` pages, as the version at
   * `seq`: the pages it changed as rows at `seq`, the rows they replaced journaled, its order
   * leaves filed in `ids`, and its `versions` row; and its root and the pages its head carries
   * ({@link Carried}).
   */
  static async write(
    this: void,
    db: MutationCtx["db"],
    name: string,
    reach: Reach<MutationCtx["db"]>,
    seq: number,
    held: Count,
  ): Promise<{
    readonly version: Version;
    readonly root: Uint8Array;
    readonly carried: ArrayBuffer | undefined;
  }> {
    const store = reach.store;
    store.stamp(seq);
    await reach.run((field) => field.stage(store, new Hashes()));
    const { tops, root } = await reach.run((field) => {
      const hashes = new Hashes();
      const tops = field.persist(store, hashes);
      return { tops, root: field.root(hashes) };
    });
    // Apart from the persist: the containers `lists` restores are read a page at a time, and each
    // read would run the persist again.
    const lists = await reach.run((field) => field.lists());
    const carried = await store.walk(
      Kinds.#tops(store, tops).map(({ key }) => key),
      (key, page) => Kinds.#below({ key, aliases: Aliases.empty }, page).map((below) => below.key),
    );
    await store.flush();
    const version = {
      seq,
      tops,
      lists,
      pages: held.rows + store.paged.rows,
      bytes: held.bytes + store.paged.bytes,
    };
    await db.insert("versions", {
      field: name,
      seq,
      tops: Bytes.buffer(tops),
      lists: Bytes.buffer(lists),
      root: Bytes.buffer(root),
      pages: version.pages,
      bytes: version.bytes,
    });
    return { version, root, carried };
  }
}
