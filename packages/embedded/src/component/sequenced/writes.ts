import { EmbeddedInvariantError } from "../../lib/error";
import { Page, type Tree } from "../../sequence/proto/pages";
import type { Meter } from "../meter";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { Fields, type Head } from "./fields";

/** What a batch, a seed or a collection writes of a field's pages and log. */
export class Writes extends Fields {
  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  /**
   * Write the pages `tree` made that are not stored, and collect the stored pages it no longer
   * reaches: deleted in this transaction when no snapshot holds the tree, else queued until the
   * last hold closes. Only the head and held snapshots name pages, so a page the head drops and
   * no hold pins is garbage. The top page is never a document: every edit rewrites it, so it is
   * held inline in the head row (`head`), and a top that becomes a child when the tree grows
   * becomes a document then, as a stored page that becomes the top when it shrinks stops being
   * one. Answers what changed in the row.
   */
  async pages(doc: Head, tree: Tree): Promise<Partial<Head>> {
    const { written, dropped } = tree.changes();
    const was = doc.top === undefined ? undefined : Bytes.hex(Bytes.of(doc.top.id));
    const top = tree.top === undefined ? undefined : await tree.page(tree.top.id);
    const now = top?.key;
    const fresh = new Set(written.map((page) => page.key));
    const gone = new Set(dropped.map((id) => Bytes.hex(id)));
    let created = 0;
    let reused = 0;
    let stored = doc.stored;
    let pages = doc.pages;
    const store = async (page: Page) => {
      const found = await this.db
        .query("treePages")
        .withIndex("by_field_and_id", (q) =>
          q.eq("field", doc.field).eq("id", Bytes.buffer(page.id)),
        )
        .first();
      if (found !== null) {
        reused++;
        // A page queued while a hold was open stays queued after the last hold closes, until its
        // scheduled collection runs; a page written again is live, whatever the holds now.
        await this.#revive(doc.field, page.id);
      } else {
        created++;
        stored++;
        await this.db.insert("treePages", {
          field: doc.field,
          id: Bytes.buffer(page.id),
          data: Bytes.buffer(page.encode()),
        });
      }
    };
    const unstore = async (id: Uint8Array) => {
      const row = this.loaded.get(Bytes.hex(id));
      if (row === undefined)
        throw new EmbeddedInvariantError("sequencer: a dropped page not loaded");
      if (doc.holds > 0)
        await this.db.insert("garbage", { field: doc.field, id: Bytes.buffer(id), page: row });
      else {
        await this.db.delete(row);
        stored--;
      }
    };
    for (const page of written)
      if (page.key !== now) {
        await store(page);
        pages++;
      }
    for (const id of dropped)
      if (Bytes.hex(id) !== was) {
        await unstore(id);
        pages--;
      }
    if (now !== was) {
      if (was !== undefined && !gone.has(was) && doc.head !== undefined) {
        await store(Page.decode(Bytes.of(doc.head)));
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
      written: doc.written + created,
      reused: doc.reused + reused,
      stored,
    };
  }

  /** A page a push writes again is live again: it leaves the garbage queue. */
  async #revive(field: string, id: Uint8Array): Promise<void> {
    for (const row of await this.db
      .query("garbage")
      .withIndex("by_field_and_id", (q) => q.eq("field", field).eq("id", Bytes.buffer(id)))
      .collect())
      await this.db.delete(row._id);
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
