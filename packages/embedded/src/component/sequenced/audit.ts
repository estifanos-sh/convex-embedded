import type { Usage } from "../../lib/limit";
import { Meter } from "../meter";
import type { Work } from "../pass";
import type { Doc, MutationCtx } from "../server";
import type { Head } from "./fields";
import { Kinds } from "./kinds";
import { Rendered } from "./rendered";
import { Rope } from "./rope";
import { Store } from "./store";
import { Texts } from "./texts";
import type { Audited } from "../../../../../docs/spec/sync/drift.yaml";

export interface Drift {
  readonly seq: number;
  readonly match: boolean;
  readonly at: number | null;
  readonly rendered: number;
  readonly version: number;
}

type Auditing = Extract<Work, { pass: "audit" }>;

/** {@link Audited} */
export class Audit {
  constructor(private readonly ctx: MutationCtx) {}

  async field(field: string, repair: boolean): Promise<Drift | null> {
    const head = await this.ctx.db
      .query("heads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
    if (head === null) return null;
    const checked = await this.#check(head);
    if (checked === null) return null;
    const fix = repair && !checked.drift.match && (await this.#fits(head, checked.json));
    await this.#record(head, checked.drift, fix);
    if (fix) await this.#repair(head, checked.json);
    return checked.drift;
  }

  async step(work: Auditing): Promise<Auditing | null> {
    const meter = new Meter(this.ctx);
    let after = work.after;
    let moved = false;
    for await (const head of this.ctx.db
      .query("heads")
      .withIndex("by_field", (q) => (after === undefined ? q : q.gt("field", after)))) {
      if (!(await meter.reserve(Audit.need(head, work.repair)))) {
        if (moved) return { ...work, ...(after === undefined ? {} : { after }) };
        await this.#oversize(head);
      } else {
        const checked = await this.#check(head);
        if (checked !== null) {
          const fix = work.repair && !checked.drift.match && (await this.#fits(head, checked.json));
          if (work.repair && !checked.drift.match && !fix && moved)
            return { ...work, ...(after === undefined ? {} : { after }) };
          await this.#record(head, checked.drift, fix);
          if (fix) await this.#repair(head, checked.json);
        }
      }
      after = head.field;
      moved = true;
    }
    return null;
  }

  static need(this: void, head: Head, repair: boolean): Partial<Usage> {
    const stored = head.stored ?? { rows: 0, bytes: 0 };
    const shown = head.shown ?? { rows: 0, bytes: 0 };
    const again = repair ? shown : { rows: 0, bytes: 0 };
    const reads = {
      databaseQueries: stored.rows + 4,
      documentsRead: stored.rows + again.rows + 2,
      bytesRead: stored.bytes + again.bytes,
    };
    return Meter.plus(Meter.STEP, reads);
  }

  async #fits(head: Head, json: string): Promise<boolean> {
    const { table, rowId, name } = head;
    if (table === undefined || rowId === undefined || name === undefined) return false;
    const grown = Rope.grown(
      { table, rowId, field: name },
      head.field,
      new TextEncoder().encode(json).length,
      1,
      0,
    );
    const shown = head.shown ?? { rows: 0, bytes: 0 };
    return await new Meter(this.ctx).reserve(
      Meter.plus(Meter.STEP, {
        documentsWritten: shown.rows + grown.rows + 2,
        bytesWritten: grown.bytes,
      }),
    );
  }

  async #check(head: Head): Promise<{ drift: Drift; json: string } | null> {
    if (head.kind === undefined || Texts.of(head.kind) !== undefined) return null;
    if (head.table === undefined || head.tops === undefined) return null;
    const db = this.ctx.db;
    const reach = await new Kinds(db, head.field, head.kind).open(
      Kinds.head(head),
      undefined,
      true,
    );
    const json = await reach.read((field) => field.json());
    const held = (await new Rendered(db).held(head)) ?? "";
    const at = Audit.#differs(held, json);
    return {
      drift: { seq: head.seq, match: at === null, at, rendered: held.length, version: json.length },
      json,
    };
  }

  static #differs(this: void, a: string, b: string): number | null {
    if (a === b) return null;
    let at = 0;
    while (at < a.length && at < b.length && a[at] === b[at]) at++;
    return at;
  }

  async #repair(head: Head, json: string): Promise<void> {
    const db = this.ctx.db;
    const old = head.shown ?? { rows: 0, bytes: 0 };
    const { count, root } = await new Rendered(db).again(head, json);
    const stored = Store.plus(head.stored, {
      rows: count.rows - old.rows,
      bytes: count.bytes - old.bytes,
    });
    await db.patch("heads", head._id, {
      rendered: root,
      shown: count,
      ...(stored === undefined ? {} : { stored }),
    });
  }

  async #row(field: string): Promise<Doc<"audits"> | null> {
    return await this.ctx.db
      .query("audits")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  async #record(head: Head, drift: Drift, repaired: boolean): Promise<void> {
    const row = await this.#row(head.field);
    if (drift.match) {
      if (row !== null) await this.ctx.db.delete("audits", row._id);
      return;
    }
    const doc = {
      field: head.field,
      ...(head.table === undefined ? {} : { table: head.table }),
      ...(head.rowId === undefined ? {} : { rowId: head.rowId }),
      ...(head.name === undefined ? {} : { name: head.name }),
      seq: head.seq,
      kind: "mismatch" as const,
      ...(drift.at === null ? {} : { at: drift.at }),
      rendered: drift.rendered,
      version: drift.version,
      repaired,
    };
    if (row === null) await this.ctx.db.insert("audits", doc);
    else await this.ctx.db.replace("audits", row._id, doc);
  }

  async #oversize(head: Head): Promise<void> {
    const row = await this.#row(head.field);
    const doc = {
      field: head.field,
      ...(head.table === undefined ? {} : { table: head.table }),
      ...(head.rowId === undefined ? {} : { rowId: head.rowId }),
      ...(head.name === undefined ? {} : { name: head.name }),
      seq: head.seq,
      kind: "oversize" as const,
      repaired: false,
    };
    if (row === null) await this.ctx.db.insert("audits", doc);
    else await this.ctx.db.replace("audits", row._id, doc);
  }
}
