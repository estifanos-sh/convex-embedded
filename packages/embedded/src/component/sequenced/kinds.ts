import { EmbeddedInvariantError } from "../../lib/error";
import { decodeEntry } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Aliases } from "../../sequence/v2/aliases";
import { Field } from "../../sequence/v2/field";
import type { Key } from "../../sequence/v2/store";
import type { Roots } from "../../sequence/v2/text";
import { Hashes } from "../../sequence/v2/view";
import type { MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Head } from "./fields";
import { Log } from "./log";
import { Store } from "./store";
import { Texts } from "./texts";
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

  /** The newest version at or below `seq`, or the oldest kept below the floor. */
  async version(seq: number): Promise<Version> {
    const row =
      (await this.db
        .query("versions")
        .withIndex("by_field_and_seq", (q) => q.eq("field", this.field).lte("seq", seq))
        .order("desc")
        .first()) ??
      (await this.db
        .query("versions")
        .withIndex("by_field_and_seq", (q) => q.eq("field", this.field))
        .first());
    if (row === null)
      throw new EmbeddedInvariantError(`sequencer: no version of ${this.field} at or below ${seq}`);
    if (row.tops === undefined)
      throw new EmbeddedInvariantError(`sequencer: ${this.field}'s version is a text's`);
    return { seq: row.seq, tops: Bytes.of(row.tops), pages: row.pages };
  }

  /**
   * The field `version` holds, read whole: its directory's pages, then the pages of every
   * container its directory names, each tree a level at a time. Its store holds every page it
   * read, so a write stamped past the version replaces them.
   */
  async open(version: Version): Promise<{ readonly field: Field; readonly store: Store<D> }> {
    const { store, roots } = await this.#directory(version);
    await Kinds.#fetch(
      store,
      roots.flatMap((held) => Store.tops(held)),
    );
    return { field: Field.open(this.kind, store, version.tops), store };
  }

  /** A version's store with its directory read, and the roots its directory names. */
  async #directory(
    version: Version,
  ): Promise<{ readonly store: Store<D>; readonly roots: Roots[]; readonly top: Key[] }> {
    const store = new Store(this.db, this.field, "", version.seq);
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
   * One answer page of a snapshot of `version` (`Texts.snapshot`): its directory's pages, then
   * every container's, as a device stages them before it opens the field from the tops `open`
   * answered.
   */
  async snapshot(
    version: Version,
    writer: string,
    after: number,
  ): Promise<{ pages: Uint8Array[]; next: number; done: boolean }> {
    const { roots, top } = await this.#directory(version);
    // A reclaim adds its pair to every sequence container, so each holds the field's aliases.
    const aliases = roots.reduce(
      (most, held) => (held.aliases.held.size > most.held.size ? held.aliases : most),
      Aliases.empty,
    );
    return await Texts.snapshot(
      this.db,
      this.field,
      version.seq,
      [...top, ...roots.flatMap((held) => Store.tops(held))],
      aliases,
      writer,
      after,
    );
  }

  /** The root at `doc`'s head: the one its newest entry carries, or the empty field's before any. */
  async root(doc: Head): Promise<Uint8Array> {
    if (doc.seq === 0) return new Field(this.kind).root(new Hashes());
    const [row] = await new Log(this.db, this.field).rows(doc.seq - 1, doc.seq);
    if (row === undefined) throw new EmbeddedInvariantError("sequencer: the head's entry");
    return decodeEntry(Bytes.of(row.entry)).root;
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
    const tops = field.persist(store, new Hashes());
    await store.flush();
    const version = { seq, tops, pages: pages + store.rows };
    await db.insert("versions", {
      field: name,
      seq,
      tops: Bytes.buffer(tops),
      tracks: Tracks.encode({ overrides: [], marks: [] }),
      pages: version.pages,
    });
    return version;
  }
}
