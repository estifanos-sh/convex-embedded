import { Aliases } from "../../sequence/v2/aliases";
import { Held, OWN } from "../../sequence/v2/held";
import { encodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Kind } from "../../sequence/schema";
import type { Meter } from "../meter";
import type { Doc, MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { type Fresh, Fields, type Head } from "./fields";
import { Floors } from "./floors";
import { Kinds } from "./kinds";
import { type Place, Rendered } from "./rendered";
import type { Searched } from "./search";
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
   * Start a field of `kind` (a text when absent) at `place`, once: its head at seq 0, empty, and
   * the secret every field shares. A text a search index names keeps where its
   * copy goes.
   */
  async create(
    field: string,
    kind: Kind | undefined,
    place: Place,
    search?: Searched,
  ): Promise<boolean> {
    if ((await this.row(field)) !== null) return false;
    await this.start(field, kind, place, search);
    return true;
  }

  /**
   * Start a field no head can exist for yet, reading nothing of it: one a row this transaction
   * inserted names under its own fresh id. A hosted insert costs no read a field.
   */
  async start(
    field: string,
    kind: Kind | undefined,
    place: Place,
    search?: Searched,
  ): Promise<void> {
    const head = Writes.empty(field, kind, place, search);
    if (kind === undefined || Texts.of(kind) !== undefined) {
      await this.db.insert("heads", head);
      await Tops.write(this.db, field, 0, Writes.#roots, 0, Texts.of(kind) === "rich");
    } else {
      const empty = Kinds.empty(this.db, field, kind);
      const { version } = await Kinds.write(this.db, field, empty, 0, 0);
      const shown = await new Rendered(this.db).start(
        place,
        field,
        await empty.read((held) => held.json()),
      );
      await this.db.insert("heads", {
        ...head,
        tops: Bytes.buffer(version.tops),
        lists: Bytes.buffer(version.lists),
        pages: version.pages,
        stored: {
          rows: empty.store.stored.rows + shown.rows,
          bytes: empty.store.stored.bytes + shown.bytes,
        },
        shown,
      });
    }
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
  ): Fresh {
    const head = {
      field,
      ...(search === undefined ? {} : { search }),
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
    if (doc._id === undefined) await db.insert("heads", { ...doc, ...moved });
    else await db.patch("heads", doc._id, moved);
  }

  /**
   * Start a field a write's unsealed `B` names (`Base.empty`): the `B` of a field with no head,
   * which holds only while none exists.
   */
  async fresh(
    field: string,
    kind: Kind | undefined,
    place: Place,
    search?: Searched,
  ): Promise<void> {
    if (!(await this.create(field, kind, place, search)))
      throw new EmbeddedInvariantError(`sequencer: an empty base for ${field}, which has a head`);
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
