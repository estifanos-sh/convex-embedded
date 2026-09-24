import { sha256Digest } from "../../lib/sha";
import { hex, unhex } from "../../merge/identity";
import type { Frame } from "../../merge/frame";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";

/**
 * Children per interior page, and interior levels above the leaves: a key's hash nibbles pick one
 * slot per level, so 4,096 leaves hold a field's groups and a fold rewrites small pages.
 */
const FANOUT = 16;
const LEVELS = 3;
const DIGEST = 32;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** One group as the arena indexes it: every field is a function of the group's frame alone. */
export interface ArenaRecord {
  readonly id: string;
  /** One past the greatest height the group's context leaves claim: where every replica places it. */
  readonly height: bigint;
  readonly root: string;
  readonly frame: string;
}

export interface ArenaPage {
  readonly digest: string;
  readonly bytes: ArrayBuffer;
}

/** A fold's arena: the root it publishes and the pages it adds and retires, or why it has none. */
export type ArenaFold =
  | {
      readonly groups: string;
      readonly causal: string;
      readonly count: number;
      readonly pages: ArenaPage[];
      readonly replaced: string[];
    }
  | { readonly finding: string };

/** An arena that disagrees with the history it names; never thrown past the fold that finds it. */
export class Finding extends Error {}

const digestOf = (bytes: Uint8Array): string =>
  hex(sha256Digest(concat(encoder.encode("arena/page\0"), bytes)));

const concat = (left: Uint8Array, right: Uint8Array): Uint8Array => {
  const out = new Uint8Array(left.length + right.length);
  out.set(left);
  out.set(right, left.length);
  return out;
};

/** The slot a key takes at each interior level, from the leading nibbles of its hash. */
const slots = (id: string): number[] => {
  const digest = sha256Digest(encoder.encode(id));
  return Array.from({ length: LEVELS }, (_, level) =>
    level % 2 === 0 ? (digest[level >> 1] ?? 0) >> 4 : (digest[level >> 1] ?? 0) & 15,
  );
};
const path = (id: string): string => slots(id).join(".");

/**
 * The shadow materialized-state index of one field epoch (C2): content-addressed pages beside the
 * history checkpoint, never read to serve and never authoritative. Its shape is a pure function of
 * the set of groups it indexes — two fixed hash-addressed levels over key-sorted leaf pages — so
 * every delivery order, fold cadence and rebuild of one history publishes the same root, and a
 * fold rewrites only the pages on the paths its tail touches.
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

  /** The causal page: the clock's leaves in actor order beside the root they digest to. */
  static causal(clock: ArrayBuffer): ArenaPage {
    const { root, leaves } = JSON.parse(decoder.decode(clock)) as {
      root: string;
      leaves: [string, string, string][];
    };
    const bytes = encoder.encode(
      JSON.stringify([root, leaves.toSorted(([left], [right]) => (left < right ? -1 : 1))]),
    );
    return { digest: digestOf(bytes), bytes: bytes.slice().buffer };
  }

  /**
   * The index after inserting `records` into the one rooted at `groups` (`""` for none), reading
   * pages through `load`. A page whose bytes do not digest to the name its parent gives it, or a
   * record the index already holds, is a finding: the arena is dropped, never trusted.
   */
  static async insert(
    groups: string,
    records: readonly ArenaRecord[],
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<{ groups: string; pages: ArenaPage[]; replaced: string[] }> {
    const pages: ArenaPage[] = [];
    const replaced: string[] = [];
    const read = async (digest: string): Promise<Uint8Array> => {
      const bytes = await load(digest);
      if (bytes === undefined) throw new Finding(`arena page ${digest} is missing`);
      const view = new Uint8Array(bytes);
      if (digestOf(view) !== digest) throw new Finding(`arena page ${digest} is corrupt`);
      replaced.push(digest);
      return view;
    };
    const write = (bytes: Uint8Array): string => {
      const digest = digestOf(bytes);
      pages.push({ digest, bytes: bytes.slice().buffer });
      return digest;
    };
    const children = async (digest: string): Promise<Uint8Array> => {
      if (digest === "") return new Uint8Array(FANOUT * DIGEST);
      const page = await read(digest);
      if (page.length !== FANOUT * DIGEST) throw new Finding(`arena page ${digest} is malformed`);
      return page.slice();
    };
    const child = (page: Uint8Array, slot: number): string => {
      const digest = page.subarray(slot * DIGEST, (slot + 1) * DIGEST);
      return digest.every((byte) => byte === 0) ? "" : hex(digest);
    };
    const set = (page: Uint8Array, slot: number, digest: string) => {
      page.set(digest === "" ? new Uint8Array(DIGEST) : unhex(digest), slot * DIGEST);
    };

    const byLeaf = new Map<string, ArenaRecord[]>();
    for (const record of records) {
      const at = path(record.id);
      byLeaf.set(at, [...(byLeaf.get(at) ?? []), record]);
    }
    const leaf = async (existing: string, added: readonly ArenaRecord[]): Promise<string> => {
      const held: [string, string, string, string][] =
        existing === "" ? [] : JSON.parse(decoder.decode(await read(existing)));
      const ids = new Set(held.map(([id]) => id));
      for (const record of added) {
        if (ids.has(record.id)) throw new Finding(`arena already holds ${record.id}`);
        ids.add(record.id);
        held.push([record.id, record.height.toString(), record.root, record.frame]);
      }
      held.sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0));
      return write(encoder.encode(JSON.stringify(held)));
    };
    /** The subtree at `prefix` (slots chosen so far) with the records under it inserted. */
    const subtree = async (digest: string, prefix: readonly number[]): Promise<string> => {
      const under = [...byLeaf].filter(([at]) =>
        prefix.every((slot, level) => at.split(".")[level] === String(slot)),
      );
      if (prefix.length === LEVELS)
        return await leaf(
          digest,
          under.flatMap(([, added]) => added),
        );
      const page = await children(digest);
      const touched = new Set(under.map(([at]) => Number(at.split(".")[prefix.length])));
      for (const slot of [...touched].toSorted((left, right) => left - right)) {
        set(page, slot, await subtree(child(page, slot), [...prefix, slot]));
      }
      return write(page);
    };
    return {
      groups: records.length === 0 ? groups : await subtree(groups, []),
      pages,
      replaced,
    };
  }

  /**
   * Every record the index rooted at `groups` holds, in key order, read whole and checked: each page
   * digests to the name its parent gives it, each record sits in the slots its key hashes to, and
   * no key repeats. Anything else is a finding.
   */
  static async records(
    groups: string,
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<ArenaRecord[]> {
    const read = async (digest: string, interior: boolean): Promise<Uint8Array> => {
      const bytes = await load(digest);
      if (bytes === undefined) throw new Finding(`arena page ${digest} is missing`);
      const view = new Uint8Array(bytes);
      if (digestOf(view) !== digest) throw new Finding(`arena page ${digest} is corrupt`);
      if (interior && view.length !== FANOUT * DIGEST) {
        throw new Finding(`arena page ${digest} is malformed`);
      }
      return view;
    };
    const child = (page: Uint8Array, slot: number): string => {
      const digest = page.subarray(slot * DIGEST, (slot + 1) * DIGEST);
      return digest.every((byte) => byte === 0) ? "" : hex(digest);
    };
    const out: ArenaRecord[] = [];
    const walk = async (digest: string, prefix: readonly number[]): Promise<void> => {
      if (prefix.length === LEVELS) {
        const held: unknown = JSON.parse(decoder.decode(await read(digest, false)));
        if (!Array.isArray(held) || held.length === 0) {
          throw new Finding("arena leaf page is malformed");
        }
        let previous: string | undefined;
        for (const entry of held) {
          const [id, height, root, frame]: unknown[] = Array.isArray(entry) ? entry : [];
          if (
            typeof id !== "string" ||
            typeof height !== "string" ||
            typeof root !== "string" ||
            typeof frame !== "string" ||
            !/^(0|[1-9][0-9]*)$/.test(height)
          ) {
            throw new Finding("arena record is malformed");
          }
          if (path(id) !== prefix.join(".")) {
            throw new Finding(`arena record ${id} sits outside its slot`);
          }
          if (previous !== undefined && previous >= id) {
            throw new Finding(`arena record ${id} is out of order`);
          }
          previous = id;
          out.push({ id, height: BigInt(height), root, frame });
        }
        return;
      }
      const page = await read(digest, true);
      for (let slot = 0; slot < FANOUT; slot += 1) {
        const next = child(page, slot);
        if (next !== "") await walk(next, [...prefix, slot]);
      }
    };
    if (groups !== "") await walk(groups, []);
    return out;
  }

  /**
   * The arena a fold publishes beside its checkpoint: the one standing on `checkpoint` with the
   * tail's records inserted, or, when that checkpoint has none, one rebuilt from `history` (the
   * checkpoint's own frames, read only then). The tail's records are checked against the heights
   * the push placed them at, and the causal page is the fold's own clock.
   */
  async fold(
    field: Doc<"fields">,
    checkpoint: Doc<"checkpoints"> | undefined,
    appended: readonly Frame[],
    placed: ReadonlyMap<string, bigint>,
    clock: ArrayBuffer,
    history: () => Promise<readonly Frame[]>,
  ): Promise<ArenaFold> {
    try {
      const records = appended.map(Arena.record);
      for (const record of records) {
        const height = placed.get(record.id);
        if (height !== record.height) {
          throw new Finding(`arena record ${record.id} disagrees with its placement`);
        }
      }
      const prior =
        checkpoint === undefined
          ? null
          : await this.ctx.db
              .query("arenaRoots")
              .withIndex("by_checkpointid", (q) => q.eq("checkpointId", checkpoint._id))
              .unique();
      const base =
        prior === null || prior.finding !== undefined
          ? { groups: "", count: 0, records: [...(await history()).map(Arena.record), ...records] }
          : { groups: prior.groups ?? "", count: prior.count, records };
      const load = async (digest: string) =>
        (
          await this.ctx.db
            .query("arenaPages")
            .withIndex("by_fieldid_and_digest", (q) =>
              q.eq("fieldId", field._id).eq("digest", digest),
            )
            .first()
        )?.bytes;
      const inserted = await Arena.insert(base.groups, base.records, load);
      const causal = Arena.causal(clock);
      return {
        groups: inserted.groups,
        causal: causal.digest,
        count: base.count + base.records.length,
        pages: [...inserted.pages, causal],
        replaced: [...inserted.replaced, ...(prior?.causal === undefined ? [] : [prior.causal])],
      };
    } catch (error) {
      if (error instanceof Finding) return { finding: error.message };
      throw error;
    }
  }

  /** Publish a fold's arena beside the checkpoint it folded, retiring the one it stood on. */
  async write(
    this: Arena<MutationCtx>,
    field: Doc<"fields">,
    checkpointId: Id<"checkpoints">,
    superseded: Id<"checkpoints"> | undefined,
    arena: ArenaFold,
  ): Promise<void> {
    if (superseded !== undefined) {
      const prior = await this.ctx.db
        .query("arenaRoots")
        .withIndex("by_checkpointid", (q) => q.eq("checkpointId", superseded))
        .unique();
      if (prior) await this.ctx.db.delete("arenaRoots", prior._id);
    }
    if ("finding" in arena) {
      console.error(`merge arena finding: ${arena.finding}`);
      await this.ctx.db.insert("arenaRoots", {
        fieldId: field._id,
        epoch: field.epoch,
        checkpointId,
        count: 0,
        finding: arena.finding,
      });
      return;
    }
    const kept = new Set(arena.pages.map((page) => page.digest));
    for (const digest of new Set(arena.replaced)) {
      if (kept.has(digest)) continue;
      const page = await this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_digest", (q) => q.eq("fieldId", field._id).eq("digest", digest))
        .first();
      if (page) await this.ctx.db.delete("arenaPages", page._id);
    }
    for (const page of arena.pages) {
      const held = await this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_digest", (q) =>
          q.eq("fieldId", field._id).eq("digest", page.digest),
        )
        .first();
      if (!held) {
        await this.ctx.db.insert("arenaPages", {
          fieldId: field._id,
          digest: page.digest,
          bytes: page.bytes,
        });
      }
    }
    await this.ctx.db.insert("arenaRoots", {
      fieldId: field._id,
      epoch: field.epoch,
      checkpointId,
      groups: arena.groups,
      causal: arena.causal,
      count: arena.count,
    });
  }
}
