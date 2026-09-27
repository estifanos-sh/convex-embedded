import type { internal } from "../_generated/api";
import { Reference } from "../../lib/reference";
import { sha256Digest } from "../../lib/sha";
import { ByteReader } from "../../merge/bytes";
import { hex, IdentityError, unhex } from "../../merge/identity";
import type { ObservationTable } from "../../merge/materialize";
import type { ContainerKind } from "../../merge/model";
import { type AuthoredOperation, decodeAuthored, encodeAuthored } from "../../merge/operation";
import { Refusal } from "../../merge/refusal";
import { record } from "../../lib/record";
import { State, scalarKey, type Observation } from "../../merge/state";
import { Frame, ROOT } from "../../merge/frame";
import { WIRE_BLOB_CHUNK_BYTES } from "../../contract/generated";
import { Blobs } from "../blob";
import { Finding, Tree, type TreeRead, type TreeUpdate } from "./tree";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";

// By name rather than through `internal`, whose value import is `convex/server`'s API proxy:
// a replica runs this module in the browser.
const ARENA_BUILD = Reference.make<typeof internal.protocol.arenaBuild>("protocol:arenaBuild");

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** One clock leaf as the clock stores it: three strings, or `undefined`. */
const leaf = (value: unknown): readonly [string, string, string] | undefined => {
  if (!Array.isArray(value) || value.length !== 3) return undefined;
  const [actor, counter, digest]: unknown[] = value;
  return typeof actor === "string" && typeof counter === "string" && typeof digest === "string"
    ? [actor, counter, digest]
    : undefined;
};

/** One group as the arena indexes it: every field is a function of the group's frame alone. */
export interface ArenaRecord {
  readonly id: string;
  /** One past the greatest height the group's context leaves claim: where every replica places it. */
  readonly height: bigint;
  readonly root: string;
  readonly frame: string;
}

/** The roots a checkpoint names: its build, each tree's top node digest, and its group count. */
export interface ArenaRoot {
  readonly build: string;
  readonly groups: string;
  /** The values index; absent once a group carries what it does not keep. */
  readonly values?: string;
  readonly causal: string;
  readonly count: number;
}

export type ArenaTree = "groups" | "values" | "root";

export interface ArenaPage {
  readonly tree: ArenaTree;
  readonly position: string;
  readonly bytes: ArrayBuffer;
  /** The row the fold read at this position, replaced in place; absent for a new position. */
  readonly id?: Id<"arenaPages">;
}

/** A fold's arena: the root it publishes and the pages it writes, why it has none, or none due. */
export type ArenaFold =
  | {
      readonly root: ArenaRoot;
      readonly pages: ArenaPage[];
      readonly removed: Id<"arenaPages">[];
    }
  | { readonly finding: string }
  | { readonly absent: true };

type Stood = Doc<"checkpoints">["arena"];

/**
 * One operation a values entry holds: the height its group was placed at, its identity, its wire
 * bytes, and for a mark its author's clock, which is what its run is resolved against.
 */
interface Held {
  readonly height: bigint;
  readonly id: string;
  readonly bytes: string;
  readonly clock?: readonly (readonly [string, string])[];
}

/** An entry past this many bytes is one the values index does not keep. */
const ENTRY_BYTES = 256 * 1024;
const DIGITS = /^(0|[1-9][0-9]*)$/;

/** `actor:counter:ordinal`, as the identity of the group it belongs to and its place there. */
const identity = (id: string) => {
  const [actor = "", counter = "", ordinal = ""] = id.split(":");
  if (!/^[0-9a-f]{32}$/.test(actor) || !DIGITS.test(counter) || !DIGITS.test(ordinal)) {
    throw new Finding(`arena operation ${id} is malformed`);
  }
  return {
    group: `${actor}:${counter}`,
    actor,
    counter: BigInt(counter),
    ordinal: Number(ordinal),
  };
};

const Held = {
  encode(held: readonly Held[]): string {
    return JSON.stringify(
      held
        .toSorted((left, right) => (left.id < right.id ? -1 : 1))
        .map(({ height, id, bytes, clock }) =>
          clock === undefined ? [`${height}`, id, bytes] : [`${height}`, id, bytes, clock],
        ),
    );
  },

  decode(payload: string): Held[] {
    const parsed: unknown = JSON.parse(payload);
    if (!Array.isArray(parsed) || parsed.length === 0) {
      throw new Finding("arena value entry is malformed");
    }
    return parsed.map((entry: unknown): Held => {
      const [height, id, bytes, clock, ...rest]: unknown[] = Array.isArray(entry) ? entry : [];
      const leaves = Array.isArray(clock)
        ? clock.map((leaf: unknown) => {
            const [actor, counter, ...more]: unknown[] = Array.isArray(leaf) ? leaf : [];
            return typeof actor === "string" && typeof counter === "string" && more.length === 0
              ? ([actor, counter] as const)
              : undefined;
          })
        : [];
      if (
        typeof height !== "string" ||
        !DIGITS.test(height) ||
        typeof id !== "string" ||
        typeof bytes !== "string" ||
        (clock !== undefined && !Array.isArray(clock)) ||
        rest.length > 0
      ) {
        throw new Finding("arena value entry is malformed");
      }
      const held = leaves.flatMap((leaf) => (leaf === undefined ? [] : [leaf]));
      if (held.length !== leaves.length) throw new Finding("arena value entry is malformed");
      return { height: BigInt(height), id, bytes, ...(clock === undefined ? {} : { clock: held }) };
    });
  },

  /** The operation an entry holds, decoded by the wire codec that encoded it. */
  operation(held: Held): AuthoredOperation {
    try {
      const reader = new ByteReader(unhex(held.bytes));
      const authored = decodeAuthored(reader);
      if (reader.rest.length === 0) return authored;
    } catch (error) {
      if (!(error instanceof Refusal || error instanceof IdentityError)) throw error;
    }
    throw new Finding(`arena operation ${held.id} is malformed`);
  },
};

/** Bytes of history one rebuild step reads: more than any one frame, so a step always advances. */
const BUILD_BYTES = 2 * 1024 * 1024;

/**
 * The materialized-state index of one field epoch (C2), derived from the history checkpoint that
 * names it, never read to serve and never authoritative. Each tree is a {@link Tree}: pages keyed by
 * position whose shape is a function of the set of entries alone, so every delivery order, fold
 * cadence and rebuild of one history publishes the same root. Pages are rows keyed by position, so
 * a fold reads its touched pages in a few ranges and rewrites them in place.
 */
export class Arena<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  static record(this: void, frame: Frame): ArenaRecord {
    return {
      id: frame.group.id,
      height:
        frame.context.leaves.reduce((top, leaf) => (leaf.height > top ? leaf.height : top), 0n) +
        1n,
      root: frame.root,
      frame: hex(sha256Digest(frame.bytes)),
    };
  }

  /** What folding a frame spends of a fold's budget: its operations, and the frame itself. */
  static weight(this: void, frame: Frame): number {
    return frame.group.operations.length + 1;
  }

  /** The causal page: the clock's leaves in actor order beside the root they digest to. */
  static causal(clock: ArrayBuffer): { digest: string; bytes: ArrayBuffer } {
    const parsed = record(JSON.parse(decoder.decode(clock)));
    const root = parsed?.root;
    const stored: unknown[] | undefined = Array.isArray(parsed?.leaves) ? parsed.leaves : undefined;
    const leaves = (stored ?? []).map(leaf).filter((each) => each !== undefined);
    if (typeof root !== "string" || stored === undefined || leaves.length !== stored.length) {
      throw new Error("A stored clock is not a root and its leaves.");
    }
    const bytes = encoder.encode(
      JSON.stringify([root, leaves.toSorted(([left], [right]) => (left < right ? -1 : 1))]),
    );
    return { digest: Tree.digest(bytes), bytes: bytes.slice().buffer };
  }

  /** Whether two roots a checkpoint could name are the same arena. */
  static same(this: void, left: Stood, right: Stood): boolean {
    const spell = (stood: Stood) =>
      stood === undefined
        ? null
        : "finding" in stood
          ? [stood.finding]
          : [stood.build, stood.groups, stood.values ?? null, stood.causal, stood.count];
    return JSON.stringify(spell(left)) === JSON.stringify(spell(right));
  }

  /** The groups index after inserting `records`; a record it already holds is a finding. */
  static async insert(
    root: string,
    records: readonly ArenaRecord[],
    read: TreeRead,
  ): Promise<TreeUpdate> {
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const record of records) {
      if (changes.has(record.id)) throw new Finding(`arena already holds ${record.id}`);
      changes.set(record.id, (held) => {
        if (held !== undefined) throw new Finding(`arena already holds ${record.id}`);
        return JSON.stringify([record.height.toString(), record.root, record.frame]);
      });
    }
    return await Tree.update(root, changes, read);
  }

  /** Every record the groups index holds, read whole and checked. */
  static async records(root: string, read: TreeRead): Promise<ArenaRecord[]> {
    return (await Tree.entries(root, read)).map(([id, payload]) => {
      const parsed: unknown = JSON.parse(payload);
      const [height, digest, frame]: unknown[] = Array.isArray(parsed) ? parsed : [];
      if (
        typeof height !== "string" ||
        typeof digest !== "string" ||
        typeof frame !== "string" ||
        !/^(0|[1-9][0-9]*)$/.test(height)
      ) {
        throw new Finding("arena record is malformed");
      }
      return { id, height: BigInt(height), root: digest, frame };
    });
  }

  /**
   * The values index after the groups `placed` (in the order the field placed them, each with its
   * height) are applied: every cell, map key and set member keeps its live contributions — none a
   * retraction or a later contribution to the slot saw — every count its sum, and every create and
   * ordered operation its own entry. `undefined` when a group carries what the index does not keep.
   */
  static async values(
    root: string,
    placed: readonly { readonly frame: Frame; readonly height: bigint }[],
    read: TreeRead,
  ): Promise<TreeUpdate | undefined> {
    const steps = new Map<string, ((held: string | undefined) => string | undefined)[]>();
    const step = (
      slot: readonly string[],
      apply: (held: string | undefined) => string | undefined,
    ) => {
      const key = JSON.stringify(slot);
      steps.set(key, [...(steps.get(key) ?? []), apply]);
    };
    for (const { frame, height } of placed) {
      const { group } = frame;
      const seen = new Map(frame.context.leaves.map((leaf) => [hex(leaf.actor), leaf.counter]));
      const clock = frame.context.leaves.map(
        (leaf) => [hex(leaf.actor), `${leaf.counter}`] as const,
      );
      for (const [ordinal, operation] of group.operations.entries()) {
        const authored = frame.operations[ordinal];
        if (authored === undefined)
          throw new Error("A frame reads an operation it does not carry.");
        const bytes = hex(encodeAuthored(authored));
        if (bytes.length > ENTRY_BYTES) return undefined;
        const held: Held = { height, id: operation.id, bytes };
        // What this operation's author saw: its group's earlier operations and its context.
        const saw = (other: Held) => {
          const { group: owner, actor, counter, ordinal: at } = identity(other.id);
          return (owner === group.id && at < ordinal) || (seen.get(actor) ?? -1n) >= counter;
        };
        const live = (keep: boolean) => (payload: string | undefined) => {
          const next = (payload === undefined ? [] : Held.decode(payload)).filter(
            (other) => !saw(other),
          );
          if (keep) next.push(held);
          return next.length === 0 ? undefined : Held.encode(next);
        };
        const own = (entry: Held) => (payload: string | undefined) => {
          if (payload !== undefined) throw new Finding(`arena already holds ${operation.id}`);
          return Held.encode([entry]);
        };
        switch (operation.type) {
          case "groupVisibilityAssign":
            return undefined;
          case "cellAssign":
            step(["cell", operation.containerId], live(true));
            break;
          case "mapAssign":
          case "mapRetract":
            step(
              ["map", operation.containerId, operation.key],
              live(operation.type === "mapAssign"),
            );
            break;
          case "setAdd":
          case "setRetract":
            step(
              ["set", operation.containerId, scalarKey(operation.value)],
              live(operation.type === "setAdd"),
            );
            break;
          case "countAdd":
            step(["count", operation.containerId], (payload) => {
              if (payload !== undefined && !/^-?(0|[1-9][0-9]*)$/.test(payload)) {
                throw new Finding("arena count is malformed");
              }
              const sum = BigInt(payload ?? "0") + BigInt(operation.delta);
              return sum === 0n ? undefined : `${sum}`;
            });
            break;
          case "textMarkAssign":
          case "textMarkRetract":
            step(["operation", operation.id], own({ ...held, clock }));
            break;
          default:
            step(["operation", operation.id], own(held));
        }
      }
    }
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const [slot, applied] of steps) {
      changes.set(slot, (held) => applied.reduce((current, apply) => apply(current), held));
    }
    return await Tree.update(root, changes, read);
  }

  /**
   * Every active container of a field whose root is a `kind`, as `State` materializes the
   * operations the values index holds, at the heights they were placed at; a count reads as its
   * sum. A mark's author saw every group its clock covers.
   */
  static async observations(
    kind: ContainerKind,
    root: string,
    read: TreeRead,
  ): Promise<ObservationTable> {
    const groups = new Map<
      string,
      {
        actor: string;
        counter: bigint;
        height: bigint;
        operations: [number, AuthoredOperation][];
        clock?: ReadonlyMap<string, bigint>;
      }
    >();
    const counts = new Map<string, string>();
    for (const [key, payload] of await Tree.entries(root, read)) {
      const slot: unknown = JSON.parse(key);
      const [tag, container]: unknown[] = Array.isArray(slot) ? slot : [];
      if (tag === "count" && typeof container === "string") {
        counts.set(container, payload);
        continue;
      }
      for (const held of Held.decode(payload)) {
        const { group, actor, counter, ordinal } = identity(held.id);
        const entry = groups.get(group) ?? { actor, counter, height: held.height, operations: [] };
        if (entry.height !== held.height) {
          throw new Finding(`arena group ${group} holds two heights`);
        }
        entry.operations.push([ordinal, Held.operation(held)]);
        if (held.clock !== undefined) {
          entry.clock = new Map(held.clock.map(([leaf, at]) => [leaf, BigInt(at)]));
        }
        groups.set(group, entry);
      }
    }
    const known = (clock: ReadonlyMap<string, bigint>) =>
      [...groups].flatMap(([id, { actor, counter }]) =>
        (clock.get(actor) ?? -1n) >= counter ? [id] : [],
      );
    const state = new State(
      {
        epoch: "0",
        containers: [{ id: ROOT, kind }],
        groups: [...groups].map(([id, entry]) => ({
          id,
          actorId: entry.actor,
          counter: `${entry.counter}`,
          epoch: "0",
          dependencyGroupIds: entry.clock === undefined ? [] : known(entry.clock),
          operations: Frame.readable(
            id,
            entry.operations.toSorted(([left], [right]) => left - right),
          ),
        })),
      },
      new Map([...groups].map(([id, { height }]) => [id, height])),
    );
    const table: Record<string, Observation> = {
      ...state.materialize([...groups.keys()]).table,
    };
    for (const [container, value] of counts) {
      if (table[container]?.kind === "count") table[container] = { kind: "count", value };
    }
    return table;
  }

  #range(fieldId: Id<"fields">, build: string, tree: ArenaTree, span?: readonly [string, string]) {
    return this.ctx.db
      .query("arenaPages")
      .withIndex("by_fieldid_and_build_and_tree_and_position", (q) => {
        const range = q.eq("fieldId", fieldId).eq("build", build).eq("tree", tree);
        return span === undefined ? range : range.gte("position", span[0]).lte("position", span[1]);
      });
  }

  /** A reader of one tree's leaves that remembers the row of every leaf it read. */
  #reader(
    fieldId: Id<"fields">,
    build: string,
    tree: ArenaTree,
    rows: Map<string, Id<"arenaPages">>,
  ): TreeRead {
    return async (ranges) => {
      const pages = new Map<string, ArrayBuffer>();
      for (const span of ranges) {
        for (const page of await this.#range(fieldId, build, tree, span).collect()) {
          pages.set(page.position, page.bytes);
          rows.set(page.position, page._id);
        }
      }
      return pages;
    };
  }

  /**
   * The trees `root` names in `build` by their top nodes' digests — empty trees when there is no
   * root yet — and the causal page the build holds.
   */
  async #stand(fieldId: Id<"fields">, build: string, root: Omit<ArenaRoot, "causal"> | undefined) {
    const [causal] = await this.#range(fieldId, build, "root", ["causal", "causal"]).take(1);
    return {
      groups: root?.groups ?? Tree.empty,
      values: root === undefined ? Tree.empty : root.values,
      count: root?.count ?? 0,
      causal,
    };
  }

  /**
   * The pages `frames` (in delivery order) add to the trees `root` names in `build`, and the root
   * they publish, with `clock` as its causal page when given. Throws a {@link Finding} when the
   * stored trees disagree with the root.
   */
  async #advance(
    fieldId: Id<"fields">,
    build: string,
    root: Omit<ArenaRoot, "causal"> | undefined,
    frames: readonly Frame[],
    clock: ArrayBuffer | undefined,
  ) {
    const stood = await this.#stand(fieldId, build, root);
    const rows = {
      groups: new Map<string, Id<"arenaPages">>(),
      values: new Map<string, Id<"arenaPages">>(),
    };
    const records = frames.map(Arena.record);
    const groups = await Arena.insert(
      stood.groups,
      records,
      this.#reader(fieldId, build, "groups", rows.groups),
    );
    const values =
      stood.values === undefined
        ? undefined
        : await Arena.values(
            stood.values,
            frames.map((frame, index) => ({ frame, height: records[index]?.height ?? 0n })),
            this.#reader(fieldId, build, "values", rows.values),
          );
    const pages: ArenaPage[] = [];
    const removed: Id<"arenaPages">[] = [];
    const page = (tree: ArenaTree, position: string, bytes: Uint8Array | ArrayBuffer) => {
      const id = (tree === "root" ? stood.causal?._id : rows[tree].get(position)) ?? undefined;
      pages.push({
        tree,
        position,
        bytes: bytes instanceof Uint8Array ? bytes.slice().buffer : bytes,
        ...(id === undefined ? {} : { id }),
      });
    };
    const tree = (name: "groups" | "values", update: TreeUpdate) => {
      for (const [position, bytes] of update.written) page(name, position, bytes);
      for (const position of update.removed) {
        const id = rows[name].get(position);
        if (id === undefined) throw new Finding(`arena page ${position} is missing`);
        removed.push(id);
      }
    };
    tree("groups", groups);
    // Where the values index stops, no root names its pages any more, and collection takes them.
    if (values !== undefined) tree("values", values);
    const causal = clock === undefined ? undefined : Arena.causal(clock);
    if (causal !== undefined) page("root", "causal", causal.bytes);
    return {
      root: {
        build,
        groups: groups.root,
        ...(values === undefined ? {} : { values: values.root }),
        count: stood.count + frames.length,
      },
      causal: causal?.digest,
      pages,
      removed,
    };
  }

  /**
   * The arena a fold publishes beside its checkpoint: the one `checkpoint` names with the tail
   * applied. A checkpoint without one (a restore's, or one holding a finding) has it rebuilt by
   * {@link build}, so the fold publishes none; a field's first fold starts one from nothing. The
   * tail's records are checked against the heights the push placed them at, and the causal page
   * is the fold's own clock.
   */
  async fold(
    field: Doc<"fields">,
    checkpoint: Doc<"checkpoints"> | undefined,
    appended: readonly Frame[],
    placed: ReadonlyMap<string, bigint>,
    clock: ArrayBuffer,
  ): Promise<ArenaFold> {
    const named = checkpoint?.arena;
    const stood = named !== undefined && "build" in named ? named : undefined;
    if (checkpoint !== undefined && stood === undefined) return { absent: true };
    try {
      for (const frame of appended) {
        if (placed.get(frame.group.id) !== Arena.record(frame).height) {
          throw new Finding(`arena record ${frame.group.id} disagrees with its placement`);
        }
      }
      const advanced = await this.#advance(
        field._id,
        stood?.build ?? `${field.epoch}`,
        stood,
        appended,
        clock,
      );
      if (advanced.causal === undefined) throw new Error("A fold's arena names no causal page.");
      return {
        root: { ...advanced.root, causal: advanced.causal },
        pages: advanced.pages,
        removed: advanced.removed,
      };
    } catch (error) {
      if (error instanceof Finding) return { finding: error.message };
      throw error;
    }
  }

  /** Write the pages an arena step computed: in place where it read a row, else new. */
  async #apply(
    this: Arena<MutationCtx>,
    fieldId: Id<"fields">,
    build: string,
    pages: readonly ArenaPage[],
    removed: readonly Id<"arenaPages">[],
  ): Promise<void> {
    for (const id of removed) await this.ctx.db.delete("arenaPages", id);
    for (const page of pages) {
      const row = { fieldId, build, tree: page.tree, position: page.position, bytes: page.bytes };
      if (page.id === undefined) await this.ctx.db.insert("arenaPages", row);
      else await this.ctx.db.replace("arenaPages", page.id, row);
    }
  }

  /**
   * Publish a fold's arena: its pages, and the root the checkpoint it folded names. A checkpoint
   * without one — its arena held a finding, or the fold stood on none — has one rebuilt.
   */
  async write(this: Arena<MutationCtx>, field: Doc<"fields">, arena: ArenaFold): Promise<Stood> {
    if ("root" in arena) {
      await this.#apply(field._id, arena.root.build, arena.pages, arena.removed);
      return arena.root;
    }
    await this.schedule(field);
    if (!("finding" in arena)) return undefined;
    console.error(`merge arena finding: ${arena.finding}`);
    return { finding: arena.finding };
  }

  /**
   * Start the field's rebuild unless one is in flight. The marker is read and written in this
   * transaction, so two schedules racing on one field serialize and one finds the other's.
   */
  async schedule(this: Arena<MutationCtx>, field: Doc<"fields">): Promise<void> {
    const running = await this.ctx.db
      .query("builds")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .first();
    if (running !== null) return;
    await this.ctx.db.insert("builds", {
      fieldId: field._id,
      epoch: field.epoch,
      offset: 0,
      count: 0,
    });
    await this.ctx.scheduler.runAfter(0, ARENA_BUILD, { fieldId: field._id });
  }

  /**
   * One bounded step of a field's rebuild: fold up to `budget` of its checkpoint's frames past the
   * marker's offset into the build the marker names, then reschedule; once the build has caught up
   * with the checkpoint, publish it there. A checkpoint's bytes are its frames in delivery order
   * and only ever grow within an epoch, so the build chases a checkpoint that folds keep extending.
   * A build whose field left the marker's epoch, or whose checkpoint has an arena, is abandoned
   * to collection. Whether collection has pages to take: a published build leaves the old ones
   * dead, and a step where the values index stops leaves its pages.
   */
  async build(
    this: Arena<MutationCtx>,
    field: Doc<"fields"> | null,
    checkpoint: Doc<"checkpoints"> | undefined,
    budget: number,
  ): Promise<boolean> {
    if (field === null) return false;
    const marker = await this.ctx.db
      .query("builds")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .first();
    if (marker === null) return false;
    const stood = checkpoint?.arena;
    if (
      field.detached ||
      field.epoch !== marker.epoch ||
      checkpoint === undefined ||
      (stood !== undefined && "build" in stood)
    ) {
      await this.ctx.db.delete("builds", marker._id);
      return false;
    }
    const build = marker._id;
    const root =
      marker.groups === undefined
        ? undefined
        : {
            build,
            groups: marker.groups,
            ...(marker.values === undefined ? {} : { values: marker.values }),
            count: marker.count,
          };
    try {
      if (marker.offset === checkpoint.bytes) {
        const advanced = await this.#advance(field._id, build, root, [], checkpoint.clock);
        await this.#apply(field._id, build, advanced.pages, advanced.removed);
        if (advanced.causal === undefined)
          throw new Error("A published arena names no causal page.");
        await this.ctx.db.patch("checkpoints", checkpoint._id, {
          arena: { ...advanced.root, causal: advanced.causal },
        });
        await this.ctx.db.delete("builds", marker._id);
        return true;
      }
      const remaining = checkpoint.bytes - marker.offset;
      const frames: Frame[] = [];
      let at = 0;
      // One chunk usually holds the step's frames; a longer read is spent only when it does not.
      for (let length = Math.min(WIRE_BLOB_CHUNK_BYTES, remaining); ; length *= 2) {
        const bytes = await new Blobs(this.ctx).range(
          checkpoint.blobId,
          marker.offset,
          Math.min(length, BUILD_BYTES, remaining),
        );
        frames.length = 0;
        at = 0;
        let spent = 0;
        while (spent < budget && at + 4 <= bytes.length) {
          const size = new DataView(bytes.buffer, bytes.byteOffset + at).getUint32(0, false);
          if (at + 4 + size > bytes.length) break;
          const frame = Frame.decode(bytes.subarray(at + 4, at + 4 + size));
          frames.push(frame);
          spent += Arena.weight(frame);
          at += 4 + size;
        }
        if (spent >= budget || bytes.length >= Math.min(BUILD_BYTES, remaining)) break;
      }
      if (frames.length === 0) throw new Error("merge checkpoint holds a truncated frame.");
      const advanced = await this.#advance(field._id, build, root, frames, undefined);
      await this.#apply(field._id, build, advanced.pages, advanced.removed);
      await this.ctx.db.patch("builds", marker._id, {
        offset: marker.offset + at,
        groups: advanced.root.groups,
        values: advanced.root.values,
        count: advanced.root.count,
      });
      await this.ctx.scheduler.runAfter(0, ARENA_BUILD, { fieldId: field._id });
      return root?.values !== undefined && advanced.root.values === undefined;
    } catch (error) {
      if (!(error instanceof Finding)) throw error;
      console.error(`merge arena finding: ${error.message}`);
      await this.ctx.db.delete("builds", marker._id);
      return false;
    }
  }

  /**
   * One bounded step of collecting a field's dead arena pages: those of every build but the one
   * its current checkpoint names, the one a rebuild in flight writes, and the one a first fold
   * starts, and the values pages of a live build whose values index stopped. At most `limit` rows
   * a call; `isDone` once none remain.
   */
  async collect(
    this: Arena<MutationCtx>,
    field: Doc<"fields">,
    current: Doc<"checkpoints"> | undefined,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const marker = await this.ctx.db
      .query("builds")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .first();
    const stood = current?.arena;
    const live = new Set<string>([
      ...(stood !== undefined && "build" in stood ? [stood.build] : []),
      ...(marker === null ? [] : [marker._id]),
      ...(current === undefined ? [`${field.epoch}`] : []),
    ]);
    const stopped = [
      ...(stood !== undefined && "build" in stood && stood.values === undefined
        ? [stood.build]
        : []),
      ...(marker !== null && marker.groups !== undefined && marker.values === undefined
        ? [marker._id]
        : []),
    ];
    let deleted = 0;
    for (const build of stopped) {
      const dead = await this.#range(field._id, build, "values").take(limit - deleted + 1);
      for (const held of dead.slice(0, limit - deleted)) {
        await this.ctx.db.delete("arenaPages", held._id);
      }
      if (dead.length > limit - deleted) return { deleted: limit, isDone: false };
      deleted += dead.length;
    }
    let after: string | undefined;
    for (;;) {
      const next = await this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_build_and_tree_and_position", (q) =>
          after === undefined
            ? q.eq("fieldId", field._id)
            : q.eq("fieldId", field._id).gt("build", after),
        )
        .first();
      if (next === null) return { deleted, isDone: true };
      after = next.build;
      if (live.has(next.build)) continue;
      if (deleted >= limit) return { deleted, isDone: false };
      const dead = await this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_build_and_tree_and_position", (q) =>
          q.eq("fieldId", field._id).eq("build", next.build),
        )
        .take(limit - deleted + 1);
      for (const held of dead.slice(0, limit - deleted)) {
        await this.ctx.db.delete("arenaPages", held._id);
      }
      if (dead.length > limit - deleted) return { deleted: limit, isDone: false };
      deleted += dead.length;
    }
  }
}
