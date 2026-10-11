import { Clock, ClockTrie, type Context, Paths } from "../../merge/clock";
import type { Frame } from "../../merge/frame";
import {
  buffer,
  lineageKey,
  provisionalKey,
  unbinary,
  unbuffer,
  unhex,
} from "../../merge/identity";
import { Blobs } from "../blob";
import { Arena, type ArenaFold, type ArenaRoot } from "./arena";
import { Images } from "./images";
import { Nodes } from "./nodes";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { read as readTime } from "../time";
import { Retention } from "../retention";
import type { Placed } from "./admission";
import type { MergeKind } from "./engine";
import { hostedError } from "../../lib/error";
import { Tallies } from "./tallies";

type Field = Doc<"fields">;
type Checkpoint = Doc<"checkpoints">;
type Address = { table: string; rowId: string; field: string };
type Settlement = {
  mutationId: string;
  inserts: readonly { ordinal: number; table: string; id: string }[];
};

/** A field's newest checkpoint and the frames its tail placed since, with their heights. */
export interface Tail {
  readonly checkpoint: Checkpoint | undefined;
  readonly frames: readonly Frame[];
  readonly heights: ReadonlyMap<string, bigint>;
  /** The context of a frame the tail carries but the field has not placed: a preview's. */
  readonly contexts?: ReadonlyMap<string, Context>;
  /** A kept root the frames stand on instead of the checkpoint's, read as it stood at `cursor`. */
  readonly stood?: { readonly root: ArenaRoot; readonly cursor: bigint };
}

/**
 * The collaborative fields of the application's rows, one row per field, with the folded
 * checkpoint it stands on and the lineage that names it.
 */
/** A replica-minted id: its table, its random prefix, then a sixteen-digit hex counter. */
const MINTED = /^([^|]+)\|([0-9a-f]{16})([0-9a-f]{16})$/;

/**
 * A minted id's parts, or `undefined` for text no replica mints. A `mints` page files its
 * counter as a number, so a counter past what one holds exactly names no minted id.
 */
const mintedOf = (lineage: string) => {
  const match = MINTED.exec(lineage);
  if (match === null) return undefined;
  const [, table, random, digits] = match;
  const counter = Number.parseInt(digits, 16);
  return Number.isSafeInteger(counter)
    ? { table, random, prefix: `${table}|${random}`, counter }
    : undefined;
};

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);
/** Consecutive counters one `mints` page holds. */
const MINT_PAGE = 32;

export class Fields<Ctx extends QueryCtx = QueryCtx> {
  /** The root each field's last publish in this transaction recorded. */
  readonly #published = new Map<Id<"fields">, Id<"roots">>();

  constructor(
    private readonly ctx: Ctx,
    private readonly arena: Arena<Ctx> = new Arena(ctx),
  ) {}

  read(at: Address): Promise<Field | null> {
    return this.ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
      )
      .unique();
  }

  /** A row's fields: one per collaborative field it declares, which Convex bounds at 1,024. */
  async list(table: string, rowId: string): Promise<Field[]> {
    return await this.ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) => q.eq("table", table).eq("rowId", rowId))
      .collect();
  }

  /** Whether the field holds any causal state: a checkpoint, or one placed group. */
  async occupied(field: Field): Promise<boolean> {
    const [checkpoint, group] = await Promise.all([
      this.checkpoint(field),
      this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_groupid", (q) => q.eq("fieldId", field._id))
        .first(),
    ]);
    return checkpoint !== undefined || group !== null;
  }

  /** The field's furthest checkpoint, or `undefined` before its first fold. */
  async checkpoint(field: Field): Promise<Checkpoint | undefined> {
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", field._id))
      .order("desc")
      .take(1);
    return checkpoint;
  }

  /**
   * A checkpoint as the wire carries it: its state image, named by the image's blob, which never
   * changes, so a replica paging it reads one image or is told it is stale. A checkpoint before
   * reads the field's log as the tail past that image.
   * reads the field's log, at most the image floor of it, as the tail past that image.
   */
  static manifest(this: void, checkpoint: Checkpoint | undefined) {
    const image = checkpoint?.image;
    if (image === undefined || checkpoint?.imageBlobId === undefined) return undefined;
    return {
      id: checkpoint.imageBlobId,
      bytes: image.bytes,
      hash: image.hash,
      throughCursor: Fields.cut(image),
    };
  }

  /**
   * The field's newest checkpoint, which every push applies its groups to in its own transaction,
   * so no frame stands past it.
   */
  async tail(field: Field): Promise<Tail> {
    return { checkpoint: await this.checkpoint(field), frames: [], heights: new Map() };
  }

  /**
   * The log cursor a checkpoint folded through. A checkpoint is read at a cursor only after the
   * push that wrote it committed, so its cursor is a timestamp, never this transaction's own.
   */
  static through(this: void, checkpoint: Checkpoint | undefined): bigint | undefined {
    const cursor = checkpoint?.throughCursor;
    if (cursor === undefined || typeof cursor === "bigint") return cursor;
    throw hostedError("EMBEDDED_INVARIANT", "A checkpoint is read inside the push that wrote it.");
  }

  /**
   * The log cursor a state image stands at. An image is read at its cut only after the push that
   * wrote it committed, as {@link through} reads a checkpoint's.
   */
  static cut(this: void, image: NonNullable<Checkpoint["image"]>): bigint {
    const cursor = image.through;
    if (typeof cursor === "bigint") return cursor;
    throw hostedError("EMBEDDED_INVARIANT", "An image is read inside the push that wrote it.");
  }

  /** Each frame's group at the height its row records it placed at. */
  static #placed(
    frames: readonly Frame[],
    heights: ReadonlyMap<string, bigint>,
  ): { readonly group: Frame["group"]; readonly height: bigint }[] {
    return frames.map(({ group }) => {
      const height = heights.get(group.id);
      if (height === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "merge tail names a group with no placement.");
      return { group, height };
    });
  }

  /**
   * The field's clock without its history: the one `checkpoint`, its newest, stores, since every
   * push applies its groups to the checkpoint it writes.
   */
  async clock(field: Field, checkpoint: Checkpoint | undefined): Promise<Clock> {
    const lineage = unbinary(await this.canonical(field));
    const nodes = new Nodes(this.ctx, field, new Paths());
    const trie = await Fields.#trie(checkpoint, [], nodes);
    return Clock.paged(trie, nodes.paths, lineage);
  }

  /**
   * The field's clock trie: the one its checkpoint files, with each of `groups` placed as its
   * actor's leaf where it is that actor's latest. A placement opens its actor's path alone, so it
   * costs a log factor of the field's writers, never their number.
   */
  static async #trie(
    checkpoint: Checkpoint | undefined,
    groups: readonly { readonly group: Frame["group"]; readonly height: bigint }[],
    nodes: Nodes,
  ): Promise<ClockTrie> {
    // The arena's causal page names the clock's summary, so a summary altered beside it is found.
    if (
      checkpoint !== undefined &&
      Arena.causal(checkpoint.clock).digest !== unbuffer(checkpoint.arena.causal)
    )
      throw hostedError("EMBEDDED_INVARIANT", "A field's stored clock is malformed.");
    let trie = ClockTrie.stored(
      new Uint8Array(checkpoint?.clock ?? new ArrayBuffer(0)),
      nodes.paths,
    );
    for (const { group, height } of groups) {
      const actor = unbinary(group.actorId);
      if (actor.length !== 16 || !/^(0|[1-9][0-9]*)$/.test(group.counter))
        throw hostedError("EMBEDDED_INVARIANT", "A field's clock holds an actor that is not one.");
      const counter = BigInt(group.counter);
      const stood = trie;
      trie = await nodes.run(() => {
        const held = stood.get(actor);
        return held === undefined || counter >= held.counter
          ? stood.with({ actor, counter, height }, nodes.paths)
          : stood;
      });
    }
    return trie;
  }

  /**
   * Apply the groups one push placed to the field's arena in the push's own transaction, so the
   * checkpoint is always the field's whole state: `frames` are the frames the push placed, in
   * placement order, each beside its placement.
   */
  async apply(
    this: Fields<MutationCtx>,
    field: Field,
    bytes: number,
    frames: readonly Frame[],
    placed: readonly Placed[],
    tallies: Tallies<MutationCtx> = new Tallies(this.ctx, field),
  ): Promise<void> {
    const checkpoint = await this.checkpoint(field);
    const heights = new Map(placed.map(({ groupId, height }) => [groupId, height]));
    const contexts = new Map(placed.map(({ groupId, context }) => [groupId, context]));
    const nodes = new Nodes(this.ctx, field, new Paths());
    const trie = await Fields.#trie(checkpoint, Fields.#placed(frames, heights), nodes);
    await nodes.file(await nodes.fresh(trie));
    const clock = trie.summary.slice().buffer;
    const arena = await this.arena.fold(field, checkpoint, frames, clock, {
      heights,
      contexts,
    });
    await this.#publish(field, checkpoint, {
      throughCursor: this.ctx.db.vars.commitTs,
      bytes: (checkpoint?.bytes ?? 0) + bytes,
      clock,
      arena,
    });
    await tallies.write(arena.tallies);
  }

  /** Write a checkpoint over `current`, carrying its image, and start an image when one is due. */
  async #publish(
    this: Fields<MutationCtx>,
    field: Field,
    current: Checkpoint | undefined,
    args: {
      throughCursor: NonNullable<Checkpoint["throughCursor"]>;
      bytes: number;
      clock: ArrayBuffer;
      arena: ArenaFold;
    },
  ): Promise<void> {
    const retention = new Retention(this.ctx);
    // A superseded checkpoint someone still reads stays, with the image it names.
    const kept = current !== undefined && (await retention.protects(current));
    const arena = await this.arena.write(field, args.arena);
    // One root per commit: a later push of the same commit to the field supersedes its root.
    const published = this.#published.get(field._id);
    const root = {
      cursor: this.ctx.db.vars.commitTs,
      through: args.throughCursor,
      root: Arena.stored(arena),
    };
    if (published === undefined)
      this.#published.set(
        field._id,
        await this.ctx.db.insert("roots", { fieldId: field._id, ...root }),
      );
    else await this.ctx.db.patch("roots", published, root);
    const { bytes } = args;
    // A newer checkpoint stands on the same state image until the next one is written.
    const image =
      current?.imageBlobId === undefined || current.image === undefined
        ? {}
        : { imageBlobId: current.imageBlobId, image: current.image };
    await this.checkpointWrite(field, {
      throughCursor: args.throughCursor,
      bytes,
      clock: args.clock,
      arena: Arena.stored(arena),
      ...image,
    });
    // An image is written in bounded steps from the checkpoint just written, pinned as it stands;
    // until it is published a pull reads the log past the image before it, or the whole log.
    if (Images.due({ bytes, ...image }))
      await new Images(this.ctx).start(field, {
        lineage: unbinary(await this.canonical(field)),
        through: args.throughCursor,
        logBytes: bytes,
        clock: args.clock,
        values: arena.values,
      });
    // It stays for collection to take once released.
    if (current && !kept) await this.checkpointRemove(current, 2);
    if (kept) await retention.schedule(field._id);
  }

  async create(this: Fields<MutationCtx>, at: Address, kind: MergeKind): Promise<Field> {
    const id = await this.ctx.db.insert("fields", {
      table: at.table,
      rowId: at.rowId,
      field: at.field,
      kind,
      detached: false,
      createdAt: readTime(),
      updatedAt: readTime(),
    });
    const field = await this.ctx.db.get("fields", id);
    if (!field) throw hostedError("EMBEDDED_INVARIANT", "Created merge field was not readable.");
    return field;
  }

  /** Detach every field of each deleted row; the history stays for the revisions that reference it. */
  async detach(
    this: Fields<MutationCtx>,
    rows: readonly { table: string; rowId: string }[],
  ): Promise<void> {
    for (const row of rows) {
      for (const field of await this.list(row.table, row.rowId)) {
        if (!field.detached) {
          await this.ctx.db.patch("fields", field._id, { detached: true, updatedAt: readTime() });
        }
      }
      // A deleted row has nothing for a hosted read to read.
      const copy = await this.ctx.db
        .query("copies")
        .withIndex("by_table_and_rowid", (q) => q.eq("table", row.table).eq("rowId", row.rowId))
        .unique();
      if (copy !== null) await this.ctx.db.delete("copies", copy._id);
    }
  }

  checkpointWrite(
    this: Fields<MutationCtx>,
    field: Field,
    checkpoint: {
      throughCursor?: Checkpoint["throughCursor"];
      bytes: number;
      clock: ArrayBuffer;
      arena: Checkpoint["arena"];
      imageBlobId?: Id<"blobs">;
      image?: Checkpoint["image"];
    },
  ): Promise<Id<"checkpoints">> {
    const now = readTime();
    return this.ctx.db.insert("checkpoints", {
      fieldId: field._id,
      ...checkpoint,
      createdAt: now,
      updatedAt: now,
    });
  }

  /** Delete a checkpoint and, when nothing else holds its image, the image's chunks up to `limit` rows. */
  async checkpointRemove(
    this: Fields<MutationCtx>,
    checkpoint: Checkpoint,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    let deleted = 0;
    if (checkpoint.imageBlobId !== undefined) {
      const image = await new Blobs(this.ctx).remove(checkpoint.imageBlobId, checkpoint._id, limit);
      deleted += image.deleted;
      if (!image.isDone || deleted >= limit) return { deleted, isDone: false };
    }
    await this.ctx.db.delete("checkpoints", checkpoint._id);
    return { deleted: deleted + 1, isDone: true };
  }

  /** The field's lineage row, keyed by its final identity; `null` for a field never seen. */
  async #lineage(at: Address) {
    const { table, rowId, field } = at;
    const finalKey = await lineageKey({ kind: "final", table, rowId, field });
    const prior = await this.ctx.db
      .query("lineages")
      .withIndex("by_finalkey", (q) => q.eq("finalKey", buffer(finalKey)))
      .unique();
    return { finalKey, prior };
  }

  /**
   * The field's canonical lineage key. A field of a row a replica inserted is canonical under the
   * provisional key its insertion derives, whenever the field is first written, because that is
   * the key its creator authored under while offline. Any other field is canonical under its
   * final key. A byte string.
   */
  async canonical(at: Address): Promise<string> {
    const { finalKey, prior } = await this.#lineage(at);
    return prior === null ? ((await this.#provisional(at)) ?? finalKey) : unbuffer(prior.key);
  }

  /**
   * The cursor of the field's newest group: a commit's placeholder for one the transaction reading
   * it placed, absent while it has none.
   */
  async head(at: Address): Promise<Doc<"effects">["appendCursor"] | undefined> {
    const field = await this.read(at);
    if (field === null) return undefined;
    const newest = await this.ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", field._id))
      .order("desc")
      .first();
    return newest?.appendCursor;
  }

  /**
   * Record who inserted a row, once, so each of its fields derives its provisional key. The
   * lineage a replay claims for the row must be an id its own identity minted for the row's table
   * that names no other row: each `(table, lineage)` and each `(table, prefix, counter)` names one
   * row, and each prefix belongs to the owner (`Effects.owner`) that first inserted under it.
   */
  async insert(
    this: Fields<MutationCtx>,
    row: { table: string; id: string; ordinal: number },
    mutationId: string,
    { identityKey, owner }: { identityKey: string; owner: string },
    lineage?: string,
  ): Promise<void> {
    const minted = lineage === undefined ? undefined : mintedOf(lineage);
    if (lineage !== undefined && minted?.table !== row.table)
      throw claimRefused(
        `A replay's insert into ${row.table} claims ${lineage}, no id minted for it.`,
      );
    const [existing, claimed] = await Promise.all([
      this.ctx.db
        .query("insertions")
        .withIndex("by_table_and_rowid", (q) => q.eq("table", row.table).eq("rowId", row.id))
        .unique(),
      lineage === undefined
        ? null
        : this.ctx.db
            .query("insertions")
            .withIndex("by_table_and_lineage", (q) =>
              q.eq("table", row.table).eq("lineage", lineage),
            )
            .unique(),
    ]);
    if (claimed !== null && claimed.rowId !== row.id)
      throw claimRefused(`A replay claims ${lineage ?? ""}, which already names another row.`);
    if (existing !== null) {
      if (existing.lineage === lineage) return;
      throw claimRefused(`A replay claims another lineage for ${row.table} ${row.id}.`);
    }
    if (minted !== undefined) {
      const page = Math.floor(minted.counter / MINT_PAGE);
      const [binding, held] = await Promise.all([
        this.ctx.db
          .query("minters")
          .withIndex("by_prefix", (q) => q.eq("prefix", minted.random))
          .unique(),
        this.ctx.db
          .query("mints")
          .withIndex("by_table_and_prefix_and_page", (q) =>
            q.eq("table", row.table).eq("prefix", minted.prefix).eq("page", page),
          )
          .unique(),
      ]);
      if (binding !== null && binding.owner !== owner)
        throw claimRefused(`A replay claims ${lineage ?? ""}, minted by another replica.`);
      if (held?.rows.some(({ counter }) => counter === minted.counter) === true)
        throw claimRefused(`A replay claims ${lineage ?? ""}, whose counter names another row.`);
      if (binding === null) await this.ctx.db.insert("minters", { prefix: minted.random, owner });
      const entry = { counter: minted.counter, rowId: row.id };
      if (held === null)
        await this.ctx.db.insert("mints", {
          table: row.table,
          prefix: minted.prefix,
          page,
          rows: [entry],
        });
      else await this.ctx.db.patch("mints", held._id, { rows: [...held.rows, entry] });
    }
    await this.ctx.db.insert("insertions", {
      table: row.table,
      rowId: row.id,
      identityKey: identityKey.slice(3),
      mutationId,
      ordinal: row.ordinal,
      ...(lineage === undefined ? {} : { lineage }),
    });
  }

  /**
   * Each row's lineage id: the id the replica that inserted it minted, or its hosted id for a row
   * no replica inserted.
   */
  async lineageOf(rows: readonly { table: string; id: string }[]): Promise<string[]> {
    return await Promise.all(
      rows.map(async ({ table, id }) => {
        const insertion = await this.ctx.db
          .query("insertions")
          .withIndex("by_table_and_rowid", (q) => q.eq("table", table).eq("rowId", id))
          .unique();
        return insertion?.lineage ?? id;
      }),
    );
  }

  /**
   * The hosted id each lineage id names, or `null` for one no replay has inserted yet. A replica
   * mints its ids as its table, one random prefix and a counter, and each insert of one files its
   * row in the `mints` page of its counter: a value naming a thousand rows reads a page per 32
   * counters, not a row each. An id no page holds is looked up by itself.
   */
  async hostedOf(rows: readonly { table: string; lineage: string }[]): Promise<(string | null)[]> {
    const found = new Map<string, string>();
    const prefixes = new Map<string, { table: string; prefix: string; pages: Set<number> }>();
    for (const { table, lineage } of rows) {
      const minted = mintedOf(lineage);
      if (minted === undefined) continue;
      const { prefix } = minted;
      const key = `${table}\u0000${prefix}`;
      const held = prefixes.get(key) ?? { table, prefix, pages: new Set<number>() };
      held.pages.add(Math.floor(minted.counter / MINT_PAGE));
      prefixes.set(key, held);
    }
    const file = (table: string, prefix: string, held: Doc<"mints"> | null) => {
      for (const { counter, rowId } of held?.rows ?? [])
        found.set(`${table}\u0000${prefix}${counter.toString(16).padStart(16, "0")}`, rowId);
    };
    // A prefix's pages are read as one range when they lie close together, else one by one.
    await Promise.all(
      [...prefixes.values()].map(async ({ table, prefix, pages }) => {
        const [first, last] = [Math.min(...pages), Math.max(...pages)];
        const index = this.ctx.db
          .query("mints")
          .withIndex("by_table_and_prefix_and_page", (q) =>
            q.eq("table", table).eq("prefix", prefix).gte("page", first).lte("page", last),
          );
        if (last - first < 2 * pages.size + 2) {
          for (const held of await index.collect()) file(table, prefix, held);
          return;
        }
        await Promise.all(
          [...pages].map(async (page) => {
            const held = await this.ctx.db
              .query("mints")
              .withIndex("by_table_and_prefix_and_page", (q) =>
                q.eq("table", table).eq("prefix", prefix).eq("page", page),
              )
              .unique();
            file(table, prefix, held);
          }),
        );
      }),
    );
    await Promise.all(
      rows
        .filter(({ table, lineage }) => !found.has(`${table}\u0000${lineage}`))
        .map(async ({ table, lineage }) => {
          const insertion = await this.ctx.db
            .query("insertions")
            .withIndex("by_table_and_lineage", (q) => q.eq("table", table).eq("lineage", lineage))
            .unique();
          if (insertion !== null) found.set(`${table}\u0000${lineage}`, insertion.rowId);
        }),
    );
    return rows.map(({ table, lineage }) => found.get(`${table}\u0000${lineage}`) ?? null);
  }

  /** The provisional key a replica-inserted row's field is canonical under, or `undefined`. */
  async #provisional(at: Address): Promise<string | undefined> {
    const insertion = await this.ctx.db
      .query("insertions")
      .withIndex("by_table_and_rowid", (q) => q.eq("table", at.table).eq("rowId", at.rowId))
      .unique();
    if (insertion === null) return undefined;
    const provisional = await provisionalKey(
      unhex(insertion.identityKey),
      insertion.mutationId,
      insertion.ordinal,
      at.table,
      at.field,
    );
    return await lineageKey({ kind: "provisional", digest: unhex(provisional.slice(3)) });
  }

  /**
   * Record the field's durable identity: its final key, and the provisional key a replica named
   * it by before the row it belongs to was inserted. Answers its canonical key.
   */
  async lineage(this: Fields<MutationCtx>, at: Address, settlement?: Settlement): Promise<string> {
    const { table, rowId, field } = at;
    const { finalKey, prior } = await this.#lineage(at);
    const insert = settlement?.inserts.find((row) => row.table === table && row.id === rowId);
    if (prior) {
      const key = unbuffer(prior.key);
      if (insert !== undefined && key !== ((await this.#provisional(at)) ?? finalKey))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge field lineage cannot be rebound.");
      return key;
    }
    const key = (await this.#provisional(at)) ?? finalKey;
    const aliased = await this.ctx.db
      .query("lineages")
      .withIndex("by_key", (q) => q.eq("key", buffer(key)))
      .unique();
    if (aliased)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge provisional lineage already resolves to another field.",
      );
    await this.ctx.db.insert("lineages", {
      key: buffer(key),
      finalKey: buffer(finalKey),
      table,
      rowId,
      field,
    });
    return key;
  }
}
