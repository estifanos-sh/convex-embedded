import { EmbeddedInvariantError } from "../../lib/error";
import type { Kind } from "../../sequence/schema";
import { State } from "../../sequence/state";
import { Page, type Tree } from "../../sequence/text/pages";
import type { Meter } from "../meter";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { Fields, type Head } from "./fields";
import { type Place, Rendered } from "./rendered";
import type { Searched } from "./search";
import { Secret } from "./secret";
import { Spans } from "./spans";
import { TreeWrites } from "./treewrites";
import { Bases } from "./versions";

/** What a batch, a seed or a collection writes of a field's pages and log. */
export class Writes extends Fields {
  /** The store each head's tree this call opened writes through, by field. */
  readonly #stores = new Map<string, TreeWrites>();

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
      initial: 0,
      prior: 0,
      pages: 0,
      written: 0,
      reused: 0,
      stored: 0,
      dropped: 0,
      holds: 0,
      floor: 0,
    };
    if (kind === undefined || kind.kind === "text") {
      await this.db.insert("heads", {
        ...head,
        spans: { batches: 0, weight: 0, bases: [{ seq: 0, batch: 0 }] },
      });
      await new Spans(this.db, field).base(0, 0, "");
      await new Rendered(this.db).start(place, field, "", true);
    } else {
      const empty = new State(kind);
      const bytes = await new Bases(this.db, field, kind).write(0, empty);
      await this.db.insert("heads", {
        ...head,
        kind,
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

  /** The field's head tree, whose pages `pages` writes. */
  head(doc: Head): Tree {
    const store = new TreeWrites(
      this.db,
      doc.field,
      doc.head,
      doc.top === undefined ? undefined : Bytes.of(doc.top.id),
      doc.holds,
    );
    this.#stores.set(doc.field, store);
    return Fields.over(store, doc.field, doc.top, doc.count);
  }

  /**
   * Write the pages `tree` (the head's, from `head`) made that are not stored, and collect the
   * stored pages it no longer reaches, through its page store. The top page is never a document:
   * every edit rewrites it, so it is held inline in the head row (`head`), and a top that becomes
   * a child when the tree grows becomes a document then, as a stored page that becomes the top
   * when it shrinks stops being one. Answers what changed in the row.
   */
  async pages(doc: Head, tree: Tree): Promise<Partial<Head>> {
    const store = this.#stores.get(doc.field);
    if (store === undefined) throw new EmbeddedInvariantError("sequencer: pages of no head tree");
    const { written, dropped } = tree.changes();
    const was = doc.top === undefined ? undefined : Bytes.hex(Bytes.of(doc.top.id));
    const top = tree.top === undefined ? undefined : await tree.page(tree.top.id);
    const now = top?.key;
    const fresh = new Set(written.map((page) => page.key));
    const gone = new Set(dropped.map((id) => Bytes.hex(id)));
    const scope = { field: new TextEncoder().encode(doc.field) };
    const keep = (page: Page) => store.write({ scope, id: page.id }, page.encode());
    const unstore = (id: Uint8Array) => store.delete({ scope, id });
    let pages = doc.pages;
    for (const page of written)
      if (page.key !== now) {
        await keep(page);
        pages++;
      }
    for (const id of dropped)
      if (Bytes.hex(id) !== was) {
        await unstore(id);
        pages--;
      }
    if (now !== was) {
      if (was !== undefined && !gone.has(was) && doc.head !== undefined) {
        await keep(Page.decode(Bytes.of(doc.head)));
        pages++;
      }
      if (top !== undefined && now !== undefined && !fresh.has(now)) {
        await unstore(top.id);
        pages--;
      }
    }
    return {
      top:
        tree.top === undefined
          ? undefined
          : { id: Bytes.buffer(tree.top.id), level: tree.top.level },
      head: top === undefined ? undefined : Bytes.buffer(top.encode()),
      count: tree.count,
      pages,
      written: doc.written + store.created,
      reused: doc.reused + store.reused,
      stored: doc.stored + store.created - store.deleted,
    };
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
    return { floor, dropped: doc.dropped + rows };
  }

  /**
   * Delete the queued garbage pages, a range of as many as `meter` leaves room for at a time,
   * until none remain or the transaction is spent; answers whether any remain.
   */
  async collect(field: string, meter: Meter): Promise<boolean> {
    let deleted = 0;
    let left = true;
    for (let room = await meter.room(Number.POSITIVE_INFINITY); room > 0 && left;) {
      const garbage = await this.db
        .query("garbage")
        .withIndex("by_field", (q) => q.eq("field", field))
        .take(room + 1);
      left = garbage.length > room;
      for (const row of garbage.slice(0, room)) {
        if ((await this.db.get(row.page)) !== null) {
          await this.db.delete(row.page);
          deleted++;
        }
        await this.db.delete(row._id);
      }
      room = await meter.room(Number.POSITIVE_INFINITY);
    }
    const doc = await this.row(field);
    if (doc !== null) await this.db.patch(doc._id, { stored: doc.stored - deleted });
    return left;
  }
}
