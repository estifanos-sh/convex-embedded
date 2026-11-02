import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { Writer } from "../../sequence/id";
import {
  decodeEntry,
  decodeResolved,
  encodeEntry,
  type Failure,
  type Path,
} from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Logged } from "../../sequence/logged";
import { Field } from "../../sequence/v2/field";
import { FOLD } from "../../sequence/v2/integrate";
import { Mint } from "../../sequence/v2/mint";
import { Op } from "../../sequence/v2/ops";
import { OrderPage } from "../../sequence/v2/order";
import { Key, type Page } from "../../sequence/v2/store";
import { Tag } from "../../sequence/v2/tag";
import { Hashes, ViewPage } from "../../sequence/v2/view";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Ancestry } from "./ancestry";
import type { Cursor, Folded } from "./branch";
import type { Linked } from "./answers";
import { Bytes } from "./bytes";
import type { Fresh, Head, Placing, Row } from "./fields";
import { Floors } from "./floors";
import { Framed } from "./framed";
import { Ids } from "./ids";
import { Kinds } from "./kinds";
import { Log } from "./log";
import { Rows } from "./rows";
import { FRAME, Overlay } from "./overlay";
import { Reach } from "./reach";
import type { Place } from "./shown";
import { Retention } from "./retention";
import { Sweeps } from "./sweeps";
import { Rope } from "./rope";
import { Store } from "./store";
import { Tops } from "./tops";
import { Writes } from "./writes";
import type { Expiry } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Cursor as CursorLaw } from "../../../../../docs/spec/fields/cost.yaml";
import type { Unplaceable } from "../../../../../docs/spec/fields/merge.yaml";
import type { Floored } from "../../../../../docs/spec/fields/pins.yaml";
import type { Line } from "../../../../../docs/spec/fields/sequencer.yaml";
import type { Chained, Sealed } from "../../../../../docs/spec/fields/base.yaml";
import type { Frame, Pairs } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Lazy } from "../../../../../docs/spec/storage/component/trees.md";

/** A record a batch places, and its queue entry: none for a hosted write's or a push's start. */
interface Waiting {
  readonly record: Placing;
  readonly entry?: Id<"queue">;
  /** Refused whole for this failure, as one whose placement alone crosses a limit is. */
  readonly refused?: Failure | undefined;
}

/** A `B` read, which a later batch-mate's read at the same base folds on from. */
interface Held<D extends QueryCtx["db"]> {
  readonly standing: number;
  readonly stand: number | undefined;
  readonly cursor: string | undefined;
  folded: number;
  readonly version: number;
  /** The field, over the version's pages it read. */
  readonly reach: Reach<D>;
  /**
   * The pages its frames wrote: a persist keeps the keys it wrote in the field's nodes, so a later
   * frame of the same `B` names them, and carries them too.
   */
  readonly overlay: Overlay;
  /** The writers it succeeded, nearest first, and the one their frames are moved into yet. */
  readonly ancestors: readonly Writer[];
  moved: Writer | undefined;
  /** Each version or fold cursor page it carried, by key, with its digest: rows never rewritten. */
  readonly digests: Map<string, Uint8Array>;
  /** {@link Chained} */
  chain?: Chain;
}

/** {@link Chained} */
interface Chain {
  readonly since: Field;
  readonly sent: Map<string, Uint8Array>;
  readonly at: number;
}

/** A `B` as `read` answers it: whole, or a link of its chain with its seal's digest ({@link Chained}). */
export interface Answer {
  readonly frame: Uint8Array;
  readonly value?: Value;
  readonly chain?: Linked["chain"];
  readonly digest?: Uint8Array;
}

/**
 * A field of any kind but text on the v2 `Field` ({@link Lazy}), as the deployment
 * reads and places it: opened in part (`Reach`), so a batch reads the pages its records touch.
 * `B` is the version at the record's base, its directory and views read whole and its orders where
 * its steps reach, the log stepped to it and the writer's records folded on (`read`), handed to the
 * compile as a frame of the pages it changed and read (`frame`, `open`); a batch places records at
 * the head, writes one version and one log page (`place`). Entries carry the canonical v2 ops
 * (`resolved`) and no positional ones, which is what a device applies.
 */
export class Composite<D extends QueryCtx["db"] = QueryCtx["db"]> {
  static readonly #later = Meter.plus(Meter.STEP, Meter.LINE);

  /** The last `B` read, which a later batch-mate's read at the same base folds on from. */
  #held: Held<D> | undefined;
  /** The writer's records `read` folded, each once. */
  placed = 0;

  constructor(
    private readonly db: D,
    private readonly name: string,
    private readonly kind: Kind,
    private readonly tops = new Tops(db, name),
    private readonly ancestry = new Ancestry(db),
  ) {}

  /**
   * `B` at `standing` with `folds`, the writer's records it lacks, in counter order: from `cursor`
   * when given (the writer's records it folded first), else the newest version at or below it, the
   * log stepped up to it (the writer's own entries placed as its own, every other applied); each
   * fold placed at `FOLD` past its place. A record standing on the floor's state (`stand`,
   * {@link Floored}) reads it with every override and own-authored-delete mark at or below the
   * floor taken out, as the head takes them out; `chained`, as a link ({@link Chained}).
   */
  async read(
    writer: Writer,
    standing: number,
    folds: readonly Folded[],
    stand: number | undefined,
    whole: boolean,
    cursor?: Cursor,
    chained = false,
  ): Promise<Answer> {
    const held = await this.#branch(writer, standing, folds, stand, cursor);
    const { tops, lists } = await held.reach.read((field) => {
      const copy = field.clone();
      return { tops: copy.persist(held.overlay, new Hashes()), lists: copy.lists() };
    });
    const carried = Composite.#carried(held.reach, held.overlay, whole);
    if (!chained)
      return {
        frame: new Framed(held.version, tops, lists, carried).encode(),
        value: await held.reach.read((field) => field.value()),
      };
    const pages = new Map<string, Uint8Array>();
    for (const [key, page] of carried) {
      const fetched = key.version < FRAME ? held.digests.get(key.key) : undefined;
      const digest = fetched ?? Composite.#page(page);
      if (key.version < FRAME) held.digests.set(key.key, digest);
      pages.set(key.key, digest);
    }
    const chain = held.chain;
    const sent = chain?.sent ?? new Map<string, Uint8Array>();
    const linked = carried.filter(([key]) => {
      const was = sent.get(key.key);
      const now = pages.get(key.key);
      return was === undefined || now === undefined || !Bytes.equal(was, now);
    });
    for (const [key] of linked) {
      const now = pages.get(key.key);
      if (now !== undefined) sent.set(key.key, now);
    }
    const value =
      chain === undefined
        ? { json: await held.reach.read((field) => field.json()) }
        : {
            edits: (await held.reach.read((field) => field.edits(chain.since))).map((edit) =>
              "value" in edit
                ? { path: [...edit.path], value: edit.value }
                : {
                    path: [...edit.path],
                    from: edit.from,
                    to: edit.to,
                    members: [...edit.members],
                  },
            ),
          };
    const at = chain === undefined ? 0 : chain.at + 1;
    const since = await held.reach.read((field) => {
      field.root(new Hashes());
      return field.clone();
    });
    held.chain = { since, sent, at };
    return {
      frame: new Framed(held.version, tops, lists, linked).encode(),
      chain: { at, whole, ...value },
      digest: Composite.#digest(held.version, tops, lists, pages),
    };
  }

  static #page(this: void, page: Uint8Array): Uint8Array {
    return new Hasher(Domain.BASE_PAGE).fixed(Uint8Array.of(0)).bytes(page).finish();
  }

  /** {@link Sealed} */
  static #digest(
    this: void,
    version: number,
    tops: Uint8Array,
    lists: Uint8Array,
    pages: ReadonlyMap<string, Uint8Array>,
  ): Uint8Array {
    const hasher = new Hasher(Domain.BASE_PAGE)
      .fixed(Uint8Array.of(1))
      .fixed(Bytes.u64(version))
      .bytes(tops)
      .bytes(lists)
      .fixed(Bytes.u64(pages.size));
    for (const key of [...pages.keys()].sort())
      hasher.text(key).fixed(pages.get(key) ?? new Uint8Array(0));
    return hasher.finish();
  }

  /** {@link Sealed} */
  static digest(this: void, frame: Uint8Array): Uint8Array {
    const { version, tops, lists, pages } = Framed.decode(frame);
    const digests = new Map<string, Uint8Array>();
    for (const [key, page] of pages) {
      if (digests.has(key.key))
        throw new EmbeddedInvariantError("sequencer: a frame names a page twice");
      digests.set(key.key, Composite.#page(page));
    }
    return Composite.#digest(version, tops, lists, digests);
  }

  /**
   * The writer's fold cursor ({@link CursorLaw}): `read`'s `B` with `folds` folded on, its pages
   * the fold changed written to `space` at `FOLD` past `through`, and its tops and lists.
   */
  async write(
    this: Composite<MutationCtx["db"]>,
    writer: Writer,
    standing: number,
    folds: readonly Folded[],
    stand: number | undefined,
    cursor: Cursor | undefined,
    space: string,
    through: number,
  ): Promise<{ readonly tops: Uint8Array; readonly lists: Uint8Array }> {
    const { reach } = await this.#branch(writer, standing, folds, stand, cursor, space);
    const store = reach.store;
    store.stamp(FOLD + through);
    await reach.run((field) => field.stage(store, new Hashes()));
    const tops = await reach.run((field) => field.persist(store, new Hashes()));
    const lists = await reach.run((field) => field.lists());
    await store.flush();
    return { tops, lists };
  }

  async #branch(
    writer: Writer,
    standing: number,
    folds: readonly Folded[],
    stand: number | undefined,
    cursor: Cursor | undefined,
    space?: string,
  ): Promise<Held<D>> {
    let held = this.#held;
    const start = cursor?.folded ?? 0;
    if (
      held === undefined ||
      held.standing !== standing ||
      held.stand !== stand ||
      held.cursor !== cursor?.key ||
      held.folded > start + folds.length
    ) {
      const opened =
        cursor === undefined
          ? await this.#canonical(writer, standing, space)
          : await this.#resumed(cursor.row);
      if (stand !== undefined) await opened.reach.run((field) => Composite.expire(field, stand));
      held = {
        standing,
        stand,
        cursor: cursor?.key,
        folded: start,
        overlay: new Overlay(),
        moved: undefined,
        digests: new Map(),
        ...opened,
      };
      this.#held = held;
    }
    for (const folded of folds.slice(held.folded - start)) {
      await Composite.#move(held, folded.writer ?? writer);
      const at = held.folded;
      await held.reach.run((field) => Composite.fold(field, writer, folded, at));
      held.folded++;
      this.placed++;
    }
    await Composite.#move(held, writer);
    return held;
  }

  /**
   * The newest version at or below `standing`, read through the shared tree or `space` over it,
   * the log stepped up to it.
   */
  async #canonical(
    writer: Writer,
    standing: number,
    space: string | undefined,
  ): Promise<Pick<Held<D>, "version" | "reach" | "ancestors">> {
    const version = Kinds.version(await this.tops.row(standing));
    const store =
      space === undefined ? undefined : new Store(this.db, this.name, space, version.seq, "");
    const reach = await new Kinds(this.db, this.name, this.kind).open(
      version,
      undefined,
      true,
      store,
    );
    const ancestors = await this.ancestry.of(writer);
    for (const row of await new Log(this.db, this.name).rows(version.seq, standing))
      await reach.run((field) => Composite.step(field, writer, row, ancestors));
    return { version: version.seq, reach, ancestors };
  }

  /** The field a cursor holds: its own pages in its space, over the shared tree at its base. */
  async #resumed(row: Doc<"folds">): Promise<Pick<Held<D>, "version" | "reach" | "ancestors">> {
    const version = Kinds.version(await this.tops.row(row.base));
    const store = new Store(this.db, this.name, row.space, version.seq, "");
    const reach = await new Kinds(this.db, this.name, this.kind).open(
      { ...version, tops: Bytes.of(row.roots), lists: Bytes.of(row.tracks) },
      undefined,
      true,
      store,
    );
    return { version: version.seq, reach, ancestors: [] };
  }

  /**
   * A reclaimed writer's frame becomes its successor's ({@link Frame}, `Field.reclaim`)
   * once the records it placed past the base are folded as its own.
   */
  static async #move(
    this: void,
    held: {
      readonly reach: Reach;
      readonly ancestors: readonly Writer[];
      moved: Writer | undefined;
    },
    writer: Writer,
  ): Promise<void> {
    if (held.ancestors.length === 0 || held.moved?.equals(writer) === true) return;
    await held.reach.run((field) => Composite.#succeed(field, writer, held.ancestors));
    held.moved = writer;
  }

  /**
   * `owner`, the writer or one of `ancestors` (the writers it succeeded, nearest first), takes the
   * frame of every ancestor older than it: the frame its device authored its records on, and the
   * one the head placed them on (`Composite.#reclaim`).
   */
  static #succeed(this: void, field: Field, owner: Writer, ancestors: readonly Writer[]): void {
    for (const ancestor of ancestors.slice(ancestors.findIndex((held) => held.equals(owner)) + 1))
      field.reclaim(ancestor, owner);
  }

  /** One logged entry, as the writer's branch takes it: placed when its own, applied otherwise. */
  static step(
    this: void,
    field: Field,
    writer: Writer,
    row: Row,
    ancestors: readonly Writer[] = [],
  ): void {
    const entry = decodeEntry(Bytes.of(row.entry));
    const owner = entry.headOf?.writer ?? entry.writer;
    const own = owner.equals(writer) || ancestors.some((ancestor) => ancestor.equals(owner));
    if (own && row.changes !== undefined) {
      if (ancestors.length > 0) Composite.#succeed(field, owner, ancestors);
      const author = entry.headOf === undefined ? owner : entry.writer;
      field.place(
        decodeResolved(Bytes.of(row.changes)),
        {
          writer: owner,
          base: row.base,
          pin: row.pin ?? row.base,
          seq: entry.seq,
          own: true,
          names: false,
        },
        new Mint(author, row.clock ?? 0),
      );
      return;
    }
    entry.resolved.forEach((op, index) =>
      field.apply(op, new Tag(entry.seq, index), entry.headOf?.writer),
    );
  }

  /** Fold the writer's record `folded`, the `at`-th of its `O`, onto `field`. */
  static fold(this: void, field: Field, writer: Writer, folded: Folded, at: number): void {
    const owner = folded.writer ?? writer;
    const author = folded.merged === false ? Writer.head(owner, folded.counter) : owner;
    field.place(
      folded.edits,
      {
        writer: owner,
        base: folded.base,
        pin: folded.pin,
        seq: FOLD + at,
        own: true,
        names: false,
      },
      new Mint(author, folded.clock ?? 0),
    );
  }

  /**
   * Take every writer's overrides, own-authored-delete marks and own runs placed at or below
   * `floor` out of `field` ({@link Expiry}). A container holding only own runs is named by no
   * version's lists, so its runs leave when a write next restores it; until then no record reads
   * them, every base standing above the floor.
   */
  static expire(this: void, field: Field, floor: number): void {
    for (const held of field.holders()) field.expire(held, floor);
  }

  /**
   * `B` as the compile receives it: the version it stands on, its tops and lists once the pages it
   * changed are written to memory, and those pages, `u64(version) lp(tops) lp(lists) count (key ‖
   * lp(page))*`. Every other page is the version's or a fold cursor's: carried too when `whole`, the
   * `B` of a field its record writes, every page it read, so its compile reads none of them again
   * in the push that read them; read by its key otherwise, but a cursor's, which the compile's store
   * of the shared tree does not reach.
   */
  static #carried<D extends QueryCtx["db"]>(
    this: void,
    reach: Reach<D>,
    overlay: Overlay,
    whole: boolean,
  ): (readonly [Key, Uint8Array])[] {
    const fetched = reach.store.fetched();
    return [
      ...Composite.#encoded(overlay),
      ...(whole ? fetched : fetched.filter(([key]) => key.version >= FOLD)),
    ];
  }

  /** The frame of a field no version holds yet: its tops and lists, and its pages. */
  static empty(this: void, field: Field): Uint8Array {
    const overlay = new Overlay();
    const tops = field.persist(overlay, new Hashes());
    return new Framed(0, tops, field.lists(), Composite.#encoded(overlay)).encode();
  }

  static #encoded(this: void, overlay: Overlay): (readonly [Key, Uint8Array])[] {
    return overlay.written().map(([key, page]) => [key, page.encode()]);
  }

  /**
   * The field a frame names, opened in part over its own pages, the ones it carried by key, and
   * the version's read as its steps reach them.
   */
  static open<D extends QueryCtx["db"]>(
    this: void,
    db: D,
    name: string,
    kind: Kind,
    frame: Uint8Array,
  ): { readonly reach: Reach<D>; readonly pages: ReadonlyMap<string, Page> } {
    const { version, tops, lists, pages } = Framed.decode(frame);
    const own = new Map<string, Page>();
    for (const [key, bytes] of pages)
      own.set(
        key.key,
        key.position.tree === "order" ? OrderPage.decode(bytes) : ViewPage.decode(bytes),
      );
    const store = new Store(db, name, "", version, undefined, own);
    const ids = new Ids(store, version);
    return { reach: new Reach(store, ids, Field.lazy(kind, store, tops, lists, ids)), pages: own };
  }

  /**
   * Place `waiting` at `doc`'s head, as many as `meter` leaves room for, each merged on its
   * writer's branch or as its Head; then the drops the floor allows as one entry of the
   * deployment's, the purge, one version, one log page and the head row. A hosted write's record
   * leaves no queue entry, its writer no root's ({@link Pairs}), and moves no floor but by its
   * mutation's floor pass (`sequencer.write`);
   * the pages its compile read (`pages`, by key) are not read again ({@link Unplaceable}). Answers
   * the loads a signal ran a placement again for. See {@link Line}.
   */
  static async place(
    this: void,
    ctx: MutationCtx,
    doc: Head | Fresh,
    kind: Kind,
    waiting: readonly Waiting[],
    hosted: boolean,
    pages?: ReadonlyMap<string, Page>,
  ): Promise<number> {
    const db = ctx.db;
    const meter = new Meter(ctx);
    const version = doc._id === undefined ? undefined : Kinds.head(doc);
    const head =
      version === undefined
        ? Kinds.empty(db, doc.field, kind)
        : await new Kinds(db, doc.field, kind).open(version, pages);
    if (!hosted) await Composite.#reclaim(db, head, waiting);
    await head.fetch(
      waiting.flatMap(({ record, refused }) =>
        refused === undefined ? Composite.#paths(record) : [],
      ),
    );
    // The batch's log page is one document: each record is placed on a copy, and one whose row
    // would carry the page past Convex's bound, or the batch's items past one array's
    // (docs/spec/runtime/limits/fields.yaml, Items), waits for the next batch, the head keeping the
    // ones before it. A first record that cannot fit alone is refused.
    const placed: Row[] = [];
    let bytes = Log.page(doc.field);
    let items = 0;
    for (const [at, { record, refused }] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Composite.#later))) break;
      const fit =
        refused !== undefined
          ? undefined
          : await head.fit(
              (field) => Composite.#place(field, record, doc.seq + at + 1),
              (held) =>
                bytes + Log.row(held.row) <= LIMITS.documentBytes &&
                (at === 0 || items + held.items <= LIMITS.arrayItems),
            );
      if (fit === undefined) {
        const first = waiting[0];
        if (at === 0 && first !== undefined) {
          const failure = first.refused ?? Rows.limited;
          const fits = (held: Row): boolean => bytes + Log.row(held) <= LIMITS.documentBytes;
          const row = Rows.refused(first.record, doc.seq + 1, failure, fits);
          const refused = { ...row, clock: 0 };
          bytes += Log.row(refused);
          placed.push(refused);
        }
        break;
      }
      bytes += Log.row(fit.row);
      items += fit.items;
      placed.push(fit.row);
    }
    const rows: Row[] = [];
    let seq = doc.seq;
    for (const [at, { record, entry }] of waiting.entries()) {
      if (at >= placed.length) break;
      seq += 1;
      const row = placed[at];
      if (row === undefined) break;
      rows.push(row);
      if (hosted) continue;
      await db.insert("placements", {
        field: doc.field,
        hex: record.hex,
        counter: record.counter,
        seq,
      });
      if (record.merged && row.head !== undefined)
        await db.insert("replaced", {
          field: doc.field,
          hex: record.hex,
          counter: record.counter,
          entry: row.entry,
        });
      if (entry !== undefined) await db.delete(entry);
    }
    if (rows.length === 0) return head.signals;
    let raised: { readonly floor: number; readonly floors: Doc<"floors"> | null } | undefined;
    if (!hosted) {
      const floors = await new Floors(db).row(doc.field);
      const kept = floors?.floor ?? 0;
      const floor = await Retention.settle(
        db,
        doc.field,
        await Retention.floor(db, doc, kept, seq),
        kept,
        new Meter(ctx, Meter.LINE),
      );
      if (floor > kept) raised = { floor, floors };
      await head.run((field) => Composite.expire(field, floor));
      const queued = await db
        .query("queue")
        .withIndex("by_field_and_needs", (q) => q.eq("field", doc.field))
        .first();
      const due = await head.run((field) =>
        field.drops(floor, queued?.needs ?? Number.POSITIVE_INFINITY),
      );
      // As many of the drops due as the page has room for: the rest drop in a later batch.
      const room = LIMITS.documentBytes - bytes;
      const weigh = (count: number): number => Log.row(Rows.dropped(seq + 1, due.slice(0, count)));
      let count = due.length;
      while (count > 0 && weigh(count) > room) count = Math.floor((count * room) / weigh(count));
      const ops = due.slice(0, count);
      if (ops.length > 0) {
        seq += 1;
        const at = seq;
        await head.run((field) =>
          ops.forEach((op, index) => field.apply(op, new Tag(at, index), undefined)),
        );
        rows.push(Rows.dropped(at, ops));
      }
      await head.run((field) => field.purge(floor));
    }
    const {
      version: written,
      root,
      carried,
    } = await Kinds.write(db, doc.field, head, seq, version?.pages ?? 0);
    const mark = Log.mark();
    await db.insert("logPages", {
      field: doc.field,
      first: doc.seq + 1,
      last: seq,
      mark,
      ...(doc.mark === undefined ? {} : { prev: doc.mark }),
      rows: Rows.rooted(rows, root),
    });
    if (doc._id === undefined) await Writes.zero(db, doc.field, kind);
    const rope =
      version === undefined
        ? Rope.fresh(db, Composite.#at(doc), doc.field, true)
        : Rope.open(db, doc);
    await rope.render(await head.run((field) => field.edits()));
    const { count: shown, root: rendered } = await rope.write();
    const stored = head.store.stored;
    await Writes.move(db, doc, {
      seq,
      mark,
      tops: Bytes.buffer(written.tops),
      lists: Bytes.buffer(written.lists),
      root: Bytes.buffer(root),
      carried,
      rendered,
      pages: written.pages,
      stored: Store.plus(Store.plus(doc.stored, stored), shown),
      shown: Store.plus(doc.shown, shown),
    });
    if (raised !== undefined) {
      await Floors.move(db, doc.field, raised.floor, raised.floors);
      await Sweeps.wake(ctx, doc.field, raised.floor);
    }
    return head.signals;
  }

  static #at(this: void, doc: Head | Fresh): Place {
    const { table, rowId, name } = doc;
    if (table === undefined || rowId === undefined || name === undefined)
      throw new EmbeddedInvariantError("sequencer: a head with no row");
    return { table, rowId, field: name };
  }

  /** Give each record's writer the frame of every writer its root pushed as before a reclaim. */
  static async #reclaim(
    this: void,
    db: MutationCtx["db"],
    head: Reach<MutationCtx["db"]>,
    waiting: readonly Waiting[],
  ): Promise<void> {
    const ancestry = new Ancestry(db);
    const seen = new Set<string>();
    for (const { record } of waiting) {
      const writer = new Writer(Bytes.of(record.writer));
      if (seen.has(writer.hex)) continue;
      seen.add(writer.hex);
      for (const ancestor of await ancestry.of(writer))
        await head.run((field) => field.reclaim(ancestor, writer));
    }
  }

  /** The ids `record` mints from: its writer's, or its Head's when it did not merge. */
  static #mint(this: void, record: Placing): Mint {
    const writer = new Writer(Bytes.of(record.writer));
    return record.merged
      ? new Mint(writer, record.clock)
      : new Mint(Writer.head(writer, record.counter), 0);
  }

  /** The containers `record`'s edits step to, each path cut at the first item it mints itself. */
  static #paths(this: void, record: Placing): Path[] {
    const { writer, clock } = Composite.#mint(record);
    return decodeResolved(Bytes.of(record.changes)).map(({ path }) => {
      const fresh = path.findIndex(
        (step) => "item" in step && step.item.writer.equals(writer) && step.item.clock >= clock,
      );
      return fresh < 0 ? path : path.slice(0, fresh);
    });
  }

  /** Place `record` at `seq`: its entry as the log keeps it. */
  /** `record` placed on `head`: its log row, and the list or tree items it placed. */
  static #place(
    this: void,
    head: Field,
    record: Placing,
    seq: number,
  ): { readonly row: Row; readonly items: number } {
    const writer = new Writer(Bytes.of(record.writer));
    const pin = record.pin ?? record.base;
    const of = record.merged ? undefined : { writer, counter: record.counter };
    const mint = Composite.#mint(record);
    const author = mint.writer;
    const clock = mint.clock;
    const edits = decodeResolved(Bytes.of(record.changes));
    const placed = head.place(
      edits,
      { writer, base: record.base, pin, seq, own: true, names: true },
      mint,
    );
    const entry = encodeEntry({
      seq,
      writer: author,
      counter: of === undefined ? record.counter : 0,
      headOf: of,
      refused: undefined,
      root: undefined,
      resolved: placed.map(([path, held]) => new Op(path, held.op)),
    });
    const row = {
      seq,
      base: record.base,
      writer: Bytes.buffer(author.bytes),
      counter: of === undefined ? record.counter : 0,
      ...(of === undefined
        ? {}
        : { head: { writer: Bytes.buffer(writer.bytes), counter: record.counter } }),
      changes: record.changes,
      pin,
      clock,
      entry: Bytes.buffer(entry),
    };
    return { row, items: edits.reduce((sum, edit) => sum + Logged.placed(edit), 0) };
  }
}
