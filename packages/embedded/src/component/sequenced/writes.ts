import { Aliases } from "../../sequence/v2/aliases";
import { Field } from "../../sequence/v2/field";
import { encodeRoots } from "../../sequence/v2/roots";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Kind } from "../../sequence/schema";
import { State } from "../../sequence/state";
import type { Meter } from "../meter";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { Fields, type Head } from "./fields";
import { Floors } from "./floors";
import { Kinds } from "./kinds";
import { type Place, Rendered } from "./rendered";
import type { Searched } from "./search";
import { Secret } from "./secret";
import { Store } from "./store";
import { Texts } from "./texts";
import { Tops } from "./tops";
import { Bases } from "./versions";

/** What a batch, a seed or a collection writes of a field's pages and log. */
export class Writes extends Fields {
  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  /** Whether this call has made sure of the driver row and secret every field shares. */
  #shared = false;

  /**
   * Start a field of `kind` (a text when absent) at `place`, once: its head at seq 0, empty, and
   * the driver row and secret every field shares. A text a search index names keeps where its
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
    const head = {
      field,
      ...(search === undefined ? {} : { search }),
      seq: 0,
      count: 0,
      prior: 0,
      dropped: 0,
      holds: 0,
    };
    if (kind === undefined || Texts.of(kind) !== undefined) {
      const empty = { order: undefined, view: undefined, marks: undefined, aliases: Aliases.empty };
      await this.db.insert("heads", {
        ...head,
        ...(kind === undefined ? {} : { kind }),
        table: place.table,
        rowId: place.rowId,
        name: place.field,
        roots: Bytes.buffer(encodeRoots(empty)),
        pages: 0,
      });
      await Tops.write(
        this.db,
        field,
        0,
        empty,
        { overrides: [], marks: [] },
        0,
        Texts.of(kind) === "rich",
      );
    } else {
      const empty = new State(kind);
      const bytes = await new Bases(this.db, field, kind).write(0, empty);
      const store = new Store(this.db, field, "", 0);
      store.indexed = false;
      const version = await Kinds.write(this.db, field, store, new Field(kind), 0, 0);
      await this.db.insert("heads", {
        ...head,
        kind,
        table: place.table,
        rowId: place.rowId,
        name: place.field,
        tops: Bytes.buffer(version.tops),
        pages: version.pages,
        state: { weight: 0, bases: [{ seq: 0, bytes }], fixed: 0 },
      });
      await new Rendered(this.db).start(place, field, empty.render([]), false);
    }
    if (this.#shared) return;
    this.#shared = true;
    await Secret.open(this.db);
    if ((await this.db.query("sequencers").first()) === null)
      await this.db.insert("sequencers", { running: false, term: 0 });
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
