import type { Value } from "convex/values";
import { decodeEntry, decodeResolved } from "../../sequence/op";
import { Writer } from "../../sequence/id";
import { Collect } from "../../sequence/v2/collect";
import { FOLD } from "../../sequence/v2/integrate";
import type { Edit } from "../../sequence/v2/ops";
import { Tag } from "../../sequence/v2/tag";
import { decodeRoots } from "../../sequence/v2/roots";
import { type Roots as Tops2, Text } from "../../sequence/v2/text";
import type { Doc, QueryCtx } from "../server";
import { Ancestry } from "./ancestry";
import { Descent } from "./descent";
import { Drops } from "./drops";
import { Frame } from "./frame";
import { Overlay } from "./overlay";
import { Ids } from "./ids";
import { Bytes as Buffers } from "./bytes";
import { Log } from "./log";
import { Rows } from "./rows";
import { Store } from "./store";
import { Standing } from "./standing";
import { Tops } from "./tops";
import { type Held, Tracks } from "./tracks";
import type { Deployment } from "../../../../../docs/spec/fields/base.yaml";
import type { Floored } from "../../../../../docs/spec/fields/pins.yaml";
import type { Frame as FrameLaw } from "../../../../../docs/spec/sync/reclaim.yaml";

/** A record of the writer, as a branch folds it: its counter, base and edits. */
export interface Folded {
  readonly counter: number;
  readonly base: number;
  /** Its floor: its own overrides at or below it stand out of its frame. */
  readonly pin: number;
  readonly edits: readonly Edit[];
  /** A writer the branch's writer succeeded by a reclaim, which placed it past the base. */
  readonly writer?: Writer;
  /**
   * The clock its ids are minted from, and whether it merged as authored (else a Head, minted
   * under its Head writer from 0): a field of any kind but text mints its list items as it
   * places them, from this walk.
   */
  readonly clock?: number;
  readonly merged?: boolean;
}

/** A mark as a rich text renders it. */
export interface Rendered {
  readonly from: number;
  readonly to: number;
  readonly key: string;
  readonly value: Value;
}

/** A fold cursor a read resumes from: its row, and the records it folded. */
export interface Cursor {
  readonly key: string;
  readonly folded: number;
  readonly row: Doc<"folds">;
}

/**
 * A writer's branch of a text ({@link Deployment}): `B(r) = C_w(S) ⊕ fold(O)`. `C_w(S)` is the
 * newest version at or below S, its view pages read whole (the handler reads the whole value) and
 * its order descended into (`Descent`), then the entries of S's batch through S: the writer's own
 * placed as it placed them, so they keep their overrides, and every other writer's applied. `O`
 * is the writer's records the branch lacks, each placed as its own in counter order past every
 * entry (`FOLD`), so a record is known to every later one. Nothing recurses: no record is
 * replayed at its own base. Each step reads the order pages it touches and the path above each.
 */
export class Branch<D extends QueryCtx["db"] = QueryCtx["db"]> {
  /** The last branch read, which a later batch-mate's read at the same base folds on from. */
  #held:
    | {
        base: number;
        stand: number | undefined;
        cursor: string | undefined;
        folded: number;
        descent: Descent<D>;
        /** The writers it succeeded, nearest first, and the one their runs are moved into yet. */
        ancestors: readonly Writer[];
        moved: Writer | undefined;
      }
    | undefined;
  /** The writer's records `branch` folded, each once. */
  placed = 0;

  constructor(
    private readonly db: D,
    readonly field: string,
    /** The fold space its nodes are written to, over the shared tree, when a cursor is written. */
    private readonly space?: string,
    private readonly tops = new Tops(db, field),
    private readonly ancestry = new Ancestry(db),
  ) {}

  /**
   * `B` at `base` with `folds`, the writer's records the branch lacks, in counter order: its text
   * and its frame. A read at the base the last read stood on, folding on from it, folds only the
   * records past those it folded.
   */
  async read(
    writer: Writer,
    base: number,
    folds: readonly Folded[],
    cursor?: Cursor,
    stand?: number,
  ): Promise<{
    readonly text: string;
    readonly frame: Uint8Array;
    readonly marks: Rendered[] | undefined;
  }> {
    const { descent } = await this.branch(writer, base, folds, cursor, stand);
    const marks = await Branch.rendered(descent);
    return {
      text: descent.text.render(),
      frame: await Branch.frame(descent, writer),
      marks,
    };
  }

  /**
   * The branch `read` answers: from `cursor` when given (the writer's records it folded first),
   * else canonical at `base`, then `folds` folded on, each at its own floor. A record standing on
   * the floor's state (`stand`, {@link Floored}) reads it with every override and
   * own-authored-delete mark at or below the floor taken out, as the head takes them out, so its
   * frame never reaches below the floor.
   */
  async branch(
    writer: Writer,
    base: number,
    folds: readonly Folded[],
    cursor?: Cursor,
    stand?: number,
  ): Promise<{ readonly descent: Descent<D> }> {
    let held = this.#held;
    const start = cursor?.folded ?? 0;
    if (
      held === undefined ||
      held.base !== base ||
      held.stand !== stand ||
      held.cursor !== cursor?.key ||
      held.folded > start + folds.length
    ) {
      const opened =
        cursor === undefined
          ? await this.canonical(writer, base, this.space)
          : { descent: await this.#resumed(cursor.row), ancestors: [] };
      held = { base, stand, cursor: cursor?.key, folded: start, moved: undefined, ...opened };
      this.#held = held;
      if (stand !== undefined) await held.descent.run((text) => Drops.expire(text, stand));
    }
    for (const folded of folds.slice(held.folded - start)) {
      await Branch.#move(held, folded.writer ?? writer);
      const at = held.folded;
      await held.descent.run((text) => Branch.fold(text, folded.writer ?? writer, folded, at));
      held.folded++;
      this.placed++;
    }
    await Branch.#move(held, writer);
    return held;
  }

  /** The text a cursor holds: its own pages in its space, over the shared tree at its base. */
  async #resumed(row: Doc<"folds">): Promise<Descent<D>> {
    const version = await this.tops.at(row.base);
    const store = new Store(this.db, this.field, row.space, version.seq, "");
    return await Branch.open(
      store,
      decodeRoots(Buffers.of(row.roots)),
      Tracks.decode(row.tracks),
      row.rich === true,
      new Ids(store, version.seq),
      new Standing(this.db, this.field, version.seq),
    );
  }

  /**
   * A reclaimed writer's frame becomes its successor's ({@link FrameLaw}, `Text.reclaim`),
   * once the records it placed past the base are folded as its own.
   */
  static async #move<D extends QueryCtx["db"]>(
    this: void,
    held: { descent: Descent<D>; ancestors: readonly Writer[]; moved: Writer | undefined },
    writer: Writer,
  ): Promise<void> {
    if (held.moved?.equals(writer) === true) return;
    held.moved = writer;
    await held.descent.run((text) => Branch.#succeed(text, writer, held.ancestors));
  }

  /**
   * `owner`, the writer or one of `ancestors` (the writers it succeeded, nearest first), takes the
   * frame of every ancestor older than it: the frame its device authored its records on, and the
   * one the head placed them on (`Place.#reclaim`).
   */
  static #succeed(this: void, text: Text, owner: Writer, ancestors: readonly Writer[]): void {
    for (const ancestor of ancestors.slice(ancestors.findIndex((held) => held.equals(owner)) + 1))
      text.reclaim(ancestor, owner);
  }

  /** `descent`'s rich text's marks as it renders them, its mark view read where it is not yet. */
  static async rendered<D extends QueryCtx["db"]>(
    this: void,
    descent: Descent<D>,
  ): Promise<Rendered[] | undefined> {
    return await descent.read((text) => Branch.marks(text));
  }

  /** A rich text's marks as it renders them, `{ from, to, key, value }` by `from`; none for a plain one. */
  static marks(this: void, text: Text): Rendered[] | undefined {
    return text.rich?.render().map(([from, to, key, value]) => ({ from, to, key, value }));
  }

  /** The writer's records `from..to` (exclusive) that wrote the field, as their rows hold them. */
  async folds(writer: Writer, from: number, to: number): Promise<Folded[]> {
    const out: Folded[] = [];
    for await (const row of this.db
      .query("records")
      .withIndex("by_field_and_hex_and_counter", (q) =>
        q.eq("field", this.field).eq("hex", writer.hex).gte("counter", from).lt("counter", to),
      ))
      out.push(Branch.folded(row));
    return out;
  }

  /** A record as its row holds it. */
  static folded(this: void, row: Doc<"records">): Folded {
    return {
      counter: row.counter,
      base: row.base,
      pin: row.pin ?? row.base,
      edits: decodeResolved(Buffers.of(row.changes)),
      clock: row.merged ? row.clock : 0,
      merged: row.merged,
    };
  }

  /**
   * The text whose version is `roots`, its pages read through `store`, with its overrides and
   * marks: its view pages (and a rich text's marks) read whole, a level at a time, and its order
   * unloaded but for the pages past the version `ids` reads at (a fold's own), which no `ids` row
   * names; every other order page, and a rich text's starts, is read as a step asks for it.
   */
  static async open<D extends QueryCtx["db"]>(
    this: void,
    store: Store<D>,
    roots: Tops2,
    held: Held,
    rich: boolean,
    ids: Ids,
    standing: Standing,
  ): Promise<Descent<D>> {
    const text = Text.open(0, roots, [...held.overrides], [...held.marks], rich, ids);
    let level = Store.tops(roots).filter(
      (key) =>
        key.position.tree !== "starts" &&
        (key.position.tree !== "order" || key.version > ids.version),
    );
    while (level.length > 0) {
      const pages = await Promise.all(level.map((key) => store.fetch(key)));
      for (const [at, key] of level.entries()) {
        const page = pages[at];
        if (page !== undefined) text.load(page, key);
      }
      level = pages
        .flatMap(Store.children)
        .filter((key) => key.position.tree !== "order" || key.version > ids.version);
    }
    return new Descent(store, ids, text, standing);
  }

  /**
   * `C_w(seq)`: canonical at `seq` with the writer's overrides, read through a store of the shared
   * tree, or of `space` over it (a fold's), and the writers it succeeded, whose entries it placed
   * as their own and whose runs `branch` makes its own.
   */
  async canonical(
    writer: Writer,
    seq: number,
    space?: string,
  ): Promise<{ descent: Descent<D>; ancestors: readonly Writer[] }> {
    const version = await this.tops.at(seq);
    const store =
      space === undefined
        ? new Store(this.db, this.field, "", version.seq)
        : new Store(this.db, this.field, space, version.seq, "");
    const ids = new Ids(store, version.seq);
    const standing = new Standing(this.db, this.field, version.seq);
    const empty = { overrides: [], marks: [] };
    const descent = await Branch.open(store, version.roots, empty, version.rich, ids, standing);
    const ancestors = await this.ancestry.of(writer);
    const chain = [writer, ...ancestors];
    await standing.load(descent.text, chain);
    // A head reclaim rewrites a retired writer's rows under its successor, placed seqs kept: at
    // this version every one of the chain's entries was the writer its aliases name for the oldest.
    const holder = descent.text.order.aliases.of(chain.at(-1) ?? writer);
    for (const held of chain)
      if (!held.equals(holder)) {
        descent.text.overrides.rename(held, holder);
        descent.text.marks.rename(held, holder);
      }
    for (const row of await new Log(this.db, this.field).rows(version.seq, seq))
      await descent.run((text) => Branch.step(text, writer, row, ancestors));
    return { descent, ancestors };
  }

  /** One logged entry, as the writer's branch takes it: placed when its own, applied otherwise. */
  static step(
    this: void,
    text: Text,
    writer: Writer,
    row: Doc<"logPages">["rows"][number],
    ancestors: readonly Writer[] = [],
  ): void {
    const entry = decodeEntry(Buffers.of(row.entry));
    const owner = entry.headOf?.writer ?? entry.writer;
    // A reclaimed writer's entries are placed as its own, then re-attributed with its runs.
    const own = owner.equals(writer) || ancestors.some((ancestor) => ancestor.equals(owner));
    if (own && row.changes !== undefined) {
      Branch.#succeed(text, owner, ancestors);
      const op = { next: 0 };
      for (const edit of Rows.changes(row))
        if (edit.form.kind === "text" || edit.form.kind === "mark")
          text.place(
            edit.form,
            {
              writer: owner,
              base: row.base,
              pin: row.pin ?? row.base,
              seq: entry.seq,
              own: true,
              names: false,
            },
            op,
          );
      return;
    }
    entry.resolved.forEach((op, index) => {
      if (op.form.kind === "drop")
        for (const [first, len] of op.form.runs) Collect.drop(text.order, first, len, entry.seq);
      if (op.form.kind === "text" || op.form.kind === "mark")
        text.apply(op.form, new Tag(entry.seq, index), entry.headOf?.writer);
    });
  }

  /** Fold the writer's record `folded`, the `at`-th of its `O`, onto `text`. */
  static fold(this: void, text: Text, writer: Writer, folded: Folded, at: number): void {
    const op = { next: 0 };
    for (const edit of folded.edits)
      if (edit.form.kind === "text" || edit.form.kind === "mark")
        text.place(
          edit.form,
          {
            writer,
            base: folded.base,
            pin: folded.pin,
            seq: FOLD + at,
            own: true,
            names: false,
          },
          op,
        );
  }

  /**
   * B's order as the token's frame carries it (`Frame`): its top, the order pages B changed or
   * read from a fold's space, and `writer`'s overrides and marks, the only ones its compile reads
   * (a branch is the shared tree with its own writer's applied), over the version its descent
   * reads.
   */
  static async frame<D extends QueryCtx["db"]>(
    this: void,
    descent: Descent<D>,
    writer: Writer,
  ): Promise<Uint8Array> {
    const version = descent.ids.version;
    const { top, pages } = await descent.run((text) => {
      const overlay = new Overlay();
      return { top: text.clone().order.persist(overlay), pages: overlay.pages() };
    });
    return new Frame(
      version,
      descent.store.space,
      top,
      pages,
      { overrides: descent.text.overrides.of(writer), marks: descent.text.marks.of(writer) },
      descent.text.order.aliases,
    ).encode();
  }
}
