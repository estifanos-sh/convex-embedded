import { Aliases } from "../../sequence/v2/aliases";
import { Held, OWN } from "../../sequence/v2/held";
import { encodeRoots } from "../../sequence/v2/roots";
import type { Kind } from "../../sequence/schema";
import type { Meter } from "../meter";
import type { Doc, MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { type Fresh, Fields, type Head } from "./fields";
import { Floors } from "./floors";
import { Kinds } from "./kinds";
import { Manifests } from "./manifests";
import { Rendered } from "./rendered";
import type { Place } from "./shown";
import type { Searched } from "./handles";
import { Secret } from "./secret";
import { Texts } from "./texts";
import { Tops } from "./tops";
import type { First } from "../../../../../docs/spec/storage/component/versions.md";

/** What a batch, a seed or a collection writes of a field's pages and log. */
export class Writes extends Fields {
  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  /** Whether this call has made sure of the secret every field shares. */
  #shared = false;

  get shared(): boolean {
    return this.#shared;
  }

  static readonly #none = { rows: 0, bytes: 0 };

  /**
   * Start a field no head exists for empty at seq 0, reading nothing of it: one a write starts and
   * writes nothing of ({@link First}).
   */
  async start(
    field: string,
    kind: Kind | undefined,
    place: Place,
    search?: Searched,
    lineage?: string,
  ): Promise<void> {
    const head = Writes.empty(field, kind, place, search, lineage);
    await Manifests.insert(this.db, head, 0);
    if (kind === undefined || Texts.of(kind) !== undefined) {
      await this.db.insert("heads", head);
      await Writes.zero(this.db, field, kind);
    } else {
      const empty = Kinds.empty(this.db, field, kind);
      const { version, root, carried } = await Kinds.write(this.db, field, empty, 0, 0, kind);
      const { count: shown, root: rendered } = await new Rendered(this.db).start(
        place,
        field,
        await empty.read((held) => held.json()),
      );
      await this.db.insert("heads", {
        ...head,
        tops: Bytes.buffer(version.tops),
        lists: Bytes.buffer(version.lists),
        root: Bytes.buffer(root),
        ...(carried === undefined ? {} : { carried }),
        rendered,
        pages: version.pages,
        stored: {
          rows: empty.store.stored.rows + shown.rows,
          bytes: empty.store.stored.bytes + shown.bytes,
        },
        shown,
      });
    }
    await this.ensure();
  }

  /** {@link First} */
  static async zero(
    this: void,
    db: MutationCtx["db"],
    field: string,
    kind: Kind | undefined,
  ): Promise<void> {
    if (kind === undefined || Texts.of(kind) !== undefined)
      await Tops.write(db, field, 0, Writes.#roots, 0, Texts.of(kind) === "rich");
    else await Kinds.write(db, field, Kinds.empty(db, field, kind), 0, 0, kind);
  }

  /** Make sure of the secret every field shares, once a call. */
  async ensure(): Promise<void> {
    if (this.#shared) return;
    this.#shared = true;
    await Secret.open(this.db);
  }

  static readonly #roots = Bytes.buffer(
    encodeRoots({
      order: undefined,
      view: undefined,
      marks: undefined,
      starts: undefined,
      aliases: Aliases.empty,
      own: new Held(OWN),
    }),
  );

  /** {@link First} */
  static empty(
    this: void,
    field: string,
    kind: Kind | undefined,
    place: Place,
    search?: Searched,
    lineage?: string,
  ): Fresh {
    const head = {
      field,
      ...(search === undefined ? {} : { search }),
      ...(lineage === undefined || lineage === place.rowId ? {} : { lineage }),
      ...(kind === undefined ? {} : { kind }),
      seq: 0,
      count: 0,
      prior: 0,
      dropped: 0,
      table: place.table,
      rowId: place.rowId,
      name: place.field,
      pages: 0,
      stored: Writes.#none,
      shown: Writes.#none,
    };
    return kind === undefined || Texts.of(kind) !== undefined
      ? { ...head, roots: Writes.#roots }
      : head;
  }

  async share(held: Doc<"keys"> | null): Promise<void> {
    this.#shared = true;
    if (held === null) await Secret.make(this.db);
  }

  static async move(
    this: void,
    db: MutationCtx["db"],
    doc: Head | Fresh,
    moved: Partial<Fresh>,
  ): Promise<void> {
    const seq = moved.seq ?? doc.seq;
    if (doc._id === undefined) {
      const head = { ...doc, ...moved };
      await db.insert("heads", head);
      await Manifests.insert(db, head, seq);
    } else {
      await db.patch("heads", doc._id, moved);
      if (doc.seq === 0 && seq > 0) await Manifests.start(db, doc.field);
    }
  }

  /**
   * Raise the log's floor to `floor` and drop the pages wholly below it, as many as `meter` leaves
   * room for: what the batch has not spent pays the dead log down.
   */
  async drop(doc: Head, floor: number, meter: Meter): Promise<Partial<Head>> {
    const dead = await this.db
      .query("logPages")
      .withIndex("by_field_and_last", (q) => q.eq("field", doc.field).lt("last", floor))
      .take(await meter.room(Number.POSITIVE_INFINITY));
    let rows = 0;
    for (const page of dead) {
      rows += page.rows.length;
      await this.db.delete(page._id);
    }
    await Floors.move(this.db, doc.field, floor);
    return { dropped: doc.dropped + rows };
  }
}
