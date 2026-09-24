import { sha256Digest } from "../../lib/sha";
import { compareBytes, hex, unhex } from "../../merge/identity";
import type { MergeScalar } from "../../merge/model";
import { containerKind } from "../../merge/operation";
import { record } from "../../lib/record";
import { comparePriority } from "../../merge/state";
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

export interface ArenaPage {
  readonly digest: string;
  readonly bytes: ArrayBuffer;
}

/** A fold's arena: the root it publishes and the pages it adds and retires, or why it has none. */
export type ArenaFold =
  | {
      readonly build: string;
      readonly groups: string;
      readonly values?: string;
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

const child = (page: Uint8Array, slot: number): string => {
  const digest = page.subarray(slot * DIGEST, (slot + 1) * DIGEST);
  return digest.every((byte) => byte === 0) ? "" : hex(digest);
};

const set = (page: Uint8Array, slot: number, digest: string) => {
  page.set(digest === "" ? new Uint8Array(DIGEST) : unhex(digest), slot * DIGEST);
};

/** The slot a key takes at each interior level, from the leading nibbles of its hash. */
const slots = (id: string): number[] => {
  const digest = sha256Digest(encoder.encode(id));
  return Array.from({ length: LEVELS }, (_, level) =>
    level % 2 === 0 ? (digest[level >> 1] ?? 0) >> 4 : (digest[level >> 1] ?? 0) & 15,
  );
};
const path = (id: string): string => slots(id).join(".");

/** A value read back from a values page, or `undefined` for anything `MergeScalar` does not spell. */
const scalar = (value: unknown): MergeScalar | undefined => {
  const fields = record(value);
  if (fields === undefined) return undefined;
  const text = (name: string) => (typeof fields[name] === "string" ? fields[name] : undefined);
  switch (fields.type) {
    case "null":
      return { type: "null" };
    case "boolean":
      return typeof fields.value === "boolean"
        ? { type: "boolean", value: fields.value }
        : undefined;
    case "string":
    case "integer": {
      const held = text("value");
      return held === undefined ? undefined : { type: fields.type, value: held };
    }
    case "float": {
      const bits = text("bits");
      return bits === undefined ? undefined : { type: "float", bits };
    }
    case "bytes": {
      const base64 = text("base64");
      return base64 === undefined ? undefined : { type: "bytes", base64 };
    }
    case "container": {
      const containerId = text("containerId");
      const kind = containerKind(fields.kind);
      if (containerId === undefined || kind === undefined) return undefined;
      return { type: "container", containerId, kind };
    }
    case "array": {
      if (!Array.isArray(fields.items)) return undefined;
      const items = fields.items.map(scalar);
      return items.every((item) => item !== undefined)
        ? { type: "array", items: items.flatMap((item) => (item === undefined ? [] : [item])) }
        : undefined;
    }
    case "object": {
      if (!Array.isArray(fields.entries)) return undefined;
      const entries = fields.entries.map((entry: unknown) => {
        const pair = record(entry);
        const held = pair === undefined ? undefined : scalar(pair.value);
        return pair === undefined || typeof pair.key !== "string" || held === undefined
          ? undefined
          : { key: pair.key, value: held };
      });
      return entries.every((entry) => entry !== undefined)
        ? {
            type: "object",
            entries: entries.flatMap((entry) => (entry === undefined ? [] : [entry])),
          }
        : undefined;
    }
    default:
      return undefined;
  }
};

/** One assignment a values slot still holds: its identity, its priority, and what it assigns. */
interface Live {
  readonly id: string;
  readonly group: string;
  readonly height: bigint;
  readonly actor: string;
  readonly counter: bigint;
  readonly ordinal: bigint;
  readonly value: MergeScalar;
}

const Live = {
  encode(live: readonly Live[]): string {
    return JSON.stringify(
      live
        .toSorted((left, right) => (left.id < right.id ? -1 : 1))
        .map((held) => [
          held.id,
          held.group,
          held.height.toString(),
          held.actor,
          held.counter.toString(),
          held.ordinal.toString(),
          held.value,
        ]),
    );
  },

  decode(payload: string): Live[] {
    const parsed: unknown = JSON.parse(payload);
    if (!Array.isArray(parsed)) throw new Finding("arena value slot is malformed");
    return parsed.map((entry: unknown) => {
      const [id, group, height, actor, counter, ordinal, value]: unknown[] = Array.isArray(entry)
        ? entry
        : [];
      const held = scalar(value);
      if (
        typeof id !== "string" ||
        typeof group !== "string" ||
        typeof actor !== "string" ||
        typeof height !== "string" ||
        typeof counter !== "string" ||
        typeof ordinal !== "string" ||
        ![height, counter, ordinal].every((digits) => /^(0|[1-9][0-9]*)$/.test(digits)) ||
        held === undefined
      ) {
        throw new Finding("arena value slot is malformed");
      }
      return {
        id,
        group,
        height: BigInt(height),
        actor,
        counter: BigInt(counter),
        ordinal: BigInt(ordinal),
        value: held,
      };
    });
  },

  /** The assignment of greatest `[height, actor, counter, ordinal]`, as `State` ranks them. */
  winner(live: readonly Live[]): Live | undefined {
    return live.reduce<Live | undefined>(
      (best, held) =>
        best === undefined ||
        comparePriority(
          [best.height, best.actor, best.counter, best.ordinal],
          [held.height, held.actor, held.counter, held.ordinal],
        ) < 0
          ? held
          : best,
      undefined,
    );
  },
};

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
    return { digest: digestOf(bytes), bytes: bytes.slice().buffer };
  }

  /**
   * The tree rooted at `root` (`""` for none) after applying `changes`, reading pages through
   * `load`: each change maps the entry its key holds (or `undefined`) to the one it holds after (or
   * `undefined` to drop it). A page whose bytes do not digest to the name its parent gives it is a
   * finding: the arena is dropped, never trusted.
   */
  static async update(
    root: string,
    changes: ReadonlyMap<string, (held: string | undefined) => string | undefined>,
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<{ root: string; pages: ArenaPage[]; replaced: string[] }> {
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
    const byLeaf = new Map<string, string[]>();
    for (const key of changes.keys()) {
      const at = path(key);
      byLeaf.set(at, [...(byLeaf.get(at) ?? []), key]);
    }
    const leaf = async (existing: string, keys: readonly string[]): Promise<string> => {
      const held = new Map(existing === "" ? [] : Arena.#entries(await read(existing)));
      for (const key of keys) {
        const next = changes.get(key)?.(held.get(key));
        if (next === undefined) held.delete(key);
        else held.set(key, next);
      }
      if (held.size === 0) return "";
      const sorted = [...held].toSorted(([left], [right]) => (left < right ? -1 : 1));
      return write(encoder.encode(JSON.stringify(sorted)));
    };
    /** The subtree at `prefix` (slots chosen so far) with the changes under it applied. */
    const subtree = async (digest: string, prefix: readonly number[]): Promise<string> => {
      const under = [...byLeaf].filter(([at]) =>
        prefix.every((slot, level) => at.split(".")[level] === String(slot)),
      );
      if (prefix.length === LEVELS)
        return await leaf(
          digest,
          under.flatMap(([, keys]) => keys),
        );
      const page = await children(digest);
      const touched = new Set(under.map(([at]) => Number(at.split(".")[prefix.length])));
      for (const slot of [...touched].toSorted((left, right) => left - right)) {
        set(page, slot, await subtree(child(page, slot), [...prefix, slot]));
      }
      return page.every((byte) => byte === 0) ? "" : write(page);
    };
    return { root: changes.size === 0 ? root : await subtree(root, []), pages, replaced };
  }

  /** The groups index after inserting `records`; a record it already holds is a finding. */
  static async insert(
    groups: string,
    records: readonly ArenaRecord[],
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<{ groups: string; pages: ArenaPage[]; replaced: string[] }> {
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const record of records) {
      if (changes.has(record.id)) throw new Finding(`arena already holds ${record.id}`);
      changes.set(record.id, (held) => {
        if (held !== undefined) throw new Finding(`arena already holds ${record.id}`);
        return JSON.stringify([record.height.toString(), record.root, record.frame]);
      });
    }
    const updated = await Arena.update(groups, changes, load);
    return { groups: updated.root, pages: updated.pages, replaced: updated.replaced };
  }

  static #entries(page: Uint8Array): [string, string][] {
    const held: unknown = JSON.parse(decoder.decode(page));
    if (!Array.isArray(held)) throw new Finding("arena leaf page is malformed");
    return held.map((entry: unknown) => {
      const [key, payload]: unknown[] = Array.isArray(entry) ? entry : [];
      if (typeof key !== "string" || typeof payload !== "string") {
        throw new Finding("arena entry is malformed");
      }
      return [key, payload];
    });
  }

  /**
   * Every entry the tree rooted at `root` holds, in key order, read whole and checked: each page
   * digests to the name its parent gives it, each entry sits in the slots its key hashes to, and
   * keys ascend. Anything else is a finding.
   */
  static async entries(
    root: string,
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<[string, string][]> {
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
    const out: [string, string][] = [];
    const walk = async (digest: string, prefix: readonly number[]): Promise<void> => {
      if (prefix.length === LEVELS) {
        const held = Arena.#entries(await read(digest, false));
        if (held.length === 0) throw new Finding("arena leaf page is empty");
        let previous: string | undefined;
        for (const [key, payload] of held) {
          if (path(key) !== prefix.join(".")) {
            throw new Finding(`arena entry ${key} sits outside its slot`);
          }
          if (previous !== undefined && previous >= key) {
            throw new Finding(`arena entry ${key} is out of order`);
          }
          previous = key;
          out.push([key, payload]);
        }
        return;
      }
      const page = await read(digest, true);
      for (let slot = 0; slot < FANOUT; slot += 1) {
        const next = child(page, slot);
        if (next !== "") await walk(next, [...prefix, slot]);
      }
    };
    if (root !== "") await walk(root, []);
    return out.toSorted(([left], [right]) => (left < right ? -1 : 1));
  }

  /** Every record the groups index rooted at `groups` holds, checked as {@link entries} reads. */
  static async records(
    groups: string,
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<ArenaRecord[]> {
    return (await Arena.entries(groups, load)).map(([id, payload]) => {
      const parsed: unknown = JSON.parse(payload);
      const [height, root, frame]: unknown[] = Array.isArray(parsed) ? parsed : [];
      if (
        typeof height !== "string" ||
        typeof root !== "string" ||
        typeof frame !== "string" ||
        !/^(0|[1-9][0-9]*)$/.test(height)
      ) {
        throw new Finding("arena record is malformed");
      }
      return { id, height: BigInt(height), root, frame };
    });
  }

  /**
   * The values index after the groups `placed` (in delivery order, each with the height it was
   * placed at) are applied to the one rooted at `values`: per cell and per map key, every
   * assignment no retraction has covered, pruned of the ones an assignment standing after them
   * supersedes. Its winner is the one of greatest priority. `undefined` when a group carries an
   * operation this index does not keep yet; the index then stays absent until a rebuild.
   */
  static async values(
    values: string,
    placed: readonly { readonly frame: Frame; readonly height: bigint }[],
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<{ root: string; pages: ArenaPage[]; replaced: string[] } | undefined> {
    const steps = new Map<string, ((live: Live[]) => Live[])[]>();
    const step = (slot: string, apply: (live: Live[]) => Live[]) =>
      steps.set(slot, [...(steps.get(slot) ?? []), apply]);
    for (const { frame, height } of placed) {
      const { group } = frame;
      const seen = new Map(frame.context.leaves.map((leaf) => [hex(leaf.actor), leaf.counter]));
      const before = (live: Live, ordinal: bigint) =>
        (live.group === group.id && live.ordinal < ordinal) ||
        (seen.get(live.actor) ?? -1n) >= live.counter;
      for (const operation of group.operations) {
        const ordinal = BigInt(operation.id.split(":")[2] ?? "0");
        switch (operation.type) {
          case "containerCreate":
            if (operation.kind !== "cell" && operation.kind !== "map") return undefined;
            break;
          case "cellAssign":
          case "mapAssign": {
            const assigned: Live = {
              id: operation.id,
              group: group.id,
              height,
              actor: group.actorId,
              counter: BigInt(group.counter),
              ordinal,
              value: operation.value,
            };
            step(
              JSON.stringify(
                operation.type === "cellAssign"
                  ? [operation.containerId]
                  : [operation.containerId, operation.key],
              ),
              (live) => [...live.filter((held) => !before(held, ordinal)), assigned],
            );
            break;
          }
          case "mapRetract":
            step(JSON.stringify([operation.containerId, operation.key]), (live) =>
              live.filter((held) => !before(held, ordinal)),
            );
            break;
          default:
            return undefined;
        }
      }
    }
    const changes = new Map<string, (held: string | undefined) => string | undefined>();
    for (const [slot, applied] of steps) {
      changes.set(slot, (held) => {
        const live = applied.reduce(
          (current, apply) => apply(current),
          held === undefined ? [] : Live.decode(held),
        );
        return live.length === 0 ? undefined : Live.encode(live);
      });
    }
    return await Arena.update(values, changes, load);
  }

  /**
   * What the values index rooted at `values` reads as, per container, in the shape `State`
   * observes a cell or a map: the live assignment of greatest priority wins each slot.
   */
  static async observations(
    values: string,
    load: (digest: string) => Promise<ArrayBuffer | undefined>,
  ): Promise<Record<string, unknown>> {
    const cells: Record<string, unknown> = {};
    const maps = new Map<string, { key: string; value: MergeScalar }[]>();
    for (const [slot, payload] of await Arena.entries(values, load)) {
      const parsed: unknown = JSON.parse(slot);
      const [container, key]: unknown[] = Array.isArray(parsed) ? parsed : [];
      if (typeof container !== "string") throw new Finding("arena value slot is malformed");
      const winner = Live.winner(Live.decode(payload));
      if (winner === undefined) throw new Finding(`arena value slot ${slot} is empty`);
      if (key === undefined) {
        cells[container] = { kind: "cell", assigned: true, value: winner.value };
      } else if (typeof key === "string") {
        maps.set(container, [...(maps.get(container) ?? []), { key, value: winner.value }]);
      } else throw new Finding("arena value slot is malformed");
    }
    const out: Record<string, unknown> = { ...cells };
    for (const [container, entries] of maps) {
      out[container] = {
        kind: "map",
        entries: entries.toSorted((left, right) =>
          compareBytes(encoder.encode(left.key), encoder.encode(right.key)),
        ),
      };
    }
    return out;
  }

  /**
   * The arena a fold publishes beside its checkpoint: the one standing on `checkpoint` with the
   * tail applied, or, when that checkpoint has none (or holds a finding), a new build from
   * `history` (the checkpoint's own frames, read only then) named `build`. The tail's records are
   * checked against the heights the push placed them at, and the causal page is the fold's own
   * clock.
   */
  async fold(
    field: Doc<"fields">,
    checkpoint: Doc<"checkpoints"> | undefined,
    appended: readonly Frame[],
    placed: ReadonlyMap<string, bigint>,
    clock: ArrayBuffer,
    build: string,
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
      const fresh = prior === null || prior.build === undefined;
      const frames = fresh ? [...(await history()), ...appended] : appended;
      const base = fresh
        ? { build, groups: "", values: "", count: 0 }
        : {
            build: prior.build ?? build,
            groups: prior.groups ?? "",
            values: prior.values,
            count: prior.count,
          };
      const load = async (digest: string) =>
        (
          await this.ctx.db
            .query("arenaPages")
            .withIndex("by_fieldid_and_build_and_digest", (q) =>
              q.eq("fieldId", field._id).eq("build", base.build).eq("digest", digest),
            )
            .first()
        )?.bytes;
      const inserted = await Arena.insert(base.groups, frames.map(Arena.record), load);
      const values =
        base.values === undefined
          ? undefined
          : await Arena.values(
              base.values,
              frames.map((frame) => ({ frame, height: Arena.record(frame).height })),
              load,
            );
      const causal = Arena.causal(clock);
      return {
        build: base.build,
        groups: inserted.groups,
        ...(values === undefined ? {} : { values: values.root }),
        causal: causal.digest,
        count: base.count + frames.length,
        pages: [...inserted.pages, ...(values?.pages ?? []), causal],
        replaced: [
          ...inserted.replaced,
          ...(values?.replaced ?? []),
          ...(fresh || prior?.causal === undefined ? [] : [prior.causal]),
        ],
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
    const page = (digest: string) =>
      this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_build_and_digest", (q) =>
          q.eq("fieldId", field._id).eq("build", arena.build).eq("digest", digest),
        )
        .first();
    const kept = new Set(arena.pages.map((held) => held.digest));
    for (const digest of new Set(arena.replaced)) {
      if (kept.has(digest)) continue;
      const held = await page(digest);
      if (held) await this.ctx.db.delete("arenaPages", held._id);
    }
    for (const written of arena.pages) {
      if (!(await page(written.digest))) {
        await this.ctx.db.insert("arenaPages", {
          fieldId: field._id,
          build: arena.build,
          digest: written.digest,
          bytes: written.bytes,
        });
      }
    }
    await this.ctx.db.insert("arenaRoots", {
      fieldId: field._id,
      epoch: field.epoch,
      checkpointId,
      build: arena.build,
      groups: arena.groups,
      ...(arena.values === undefined ? {} : { values: arena.values }),
      causal: arena.causal,
      count: arena.count,
    });
  }

  /**
   * One bounded step of collecting a field's dead arenas: the roots no current checkpoint stands
   * on (a superseded epoch's, or a finding's), and the pages of every build but the one the
   * field's current checkpoint names. At most `limit` rows a call; `isDone` once none remain.
   * Called from the retention pass, so it runs where every other collection does.
   */
  async collect(
    this: Arena<MutationCtx>,
    field: Doc<"fields">,
    current: Id<"checkpoints"> | undefined,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    let budget = limit;
    const roots = await this.ctx.db
      .query("arenaRoots")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .take(limit + 1);
    const live = roots.find(
      (root) =>
        root.checkpointId === current && root.epoch === field.epoch && root.build !== undefined,
    );
    for (const root of roots) {
      if (root === live || budget <= 0) continue;
      await this.ctx.db.delete("arenaRoots", root._id);
      budget -= 1;
    }
    const build = live?.build;
    const ranges = [
      this.ctx.db
        .query("arenaPages")
        .withIndex("by_fieldid_and_build_and_digest", (q) =>
          build === undefined
            ? q.eq("fieldId", field._id)
            : q.eq("fieldId", field._id).lt("build", build),
        ),
      ...(build === undefined
        ? []
        : [
            this.ctx.db
              .query("arenaPages")
              .withIndex("by_fieldid_and_build_and_digest", (q) =>
                q.eq("fieldId", field._id).gt("build", build),
              ),
          ]),
    ];
    let more = roots.length > limit;
    for (const range of ranges) {
      if (budget <= 0) {
        more = true;
        break;
      }
      const dead = await range.take(budget + 1);
      for (const held of dead.slice(0, budget)) await this.ctx.db.delete("arenaPages", held._id);
      more ||= dead.length > budget;
      budget -= Math.min(budget, dead.length);
    }
    return { deleted: limit - budget, isDone: !more };
  }
}
