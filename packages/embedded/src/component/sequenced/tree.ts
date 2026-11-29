import { type Infer, v } from "convex/values";

import { hostedError } from "../../lib/error";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Keys } from "./keys";
import type { Dead, Moved, Paged } from "../../../../../docs/spec/fields/log.yaml";

const FAN = 64;

export const entryValidator = () =>
  v.object({
    k: v.string(),
    id: v.string(),
    n: v.number(),
    vis: v.number(),
    u: v.number(),
    live: v.optional(v.number()),
    ts: v.commitTs(),
  });
export type Entry = Infer<ReturnType<typeof entryValidator>>;

export const containerValidator = () =>
  v.object({
    slot: v.string(),
    depth: v.number(),
    entries: v.array(entryValidator()),
  });
export type Container = Infer<ReturnType<typeof containerValidator>>;

interface Visit {
  readonly id: Id<"fieldNodes"> | undefined;
  readonly entries: readonly Entry[];
  readonly lo: string;
  readonly hi: string | undefined;
  readonly offset: number;
  readonly units: number;
  readonly level: number;
  readonly kids: Map<number, Visit>;
  readonly pages: Map<number, Hit>;
}

/** The node and page documents a field's trees have read; neither is ever patched. */
export interface Read {
  readonly nodes: Map<string, Promise<Doc<"fieldNodes">>>;
  readonly bodies: Map<string, Promise<string>>;
}

export interface Hit {
  readonly k: string;
  readonly lo: string;
  readonly hi: string | undefined;
  readonly id: string | undefined;
  readonly n: number;
  readonly vis: number;
  readonly u: number;
  readonly offset: number;
  readonly units: number;
  readonly stub?: boolean;
  body?: string;
  replace?: readonly Entry[];
}

const EMPTY = '{"w":[],"r":[]}';

const NODE_FIRST = (): never => {
  throw hostedError("EMBEDDED_INVARIANT", "a page tree's node is gone");
};

const living = ({ n, live }: Entry): number => live ?? n;

const overlaps = (
  want: readonly (readonly [string, string])[],
  lo: string,
  hi: string | undefined,
) => want.some(([a, b]) => lo <= b && (hi === undefined || a < hi));

/** {@link Paged} */
export class Tree {
  readonly #top: Visit;
  #hits: Hit[] = [];

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly container: Container | undefined,
    private readonly read: Read,
  ) {
    this.#top = {
      id: undefined,
      entries: container?.entries ?? [],
      lo: Keys.MIN,
      hi: undefined,
      offset: 0,
      units: 0,
      level: container?.depth ?? 1,
      kids: new Map(),
      pages: new Map(),
    };
  }

  get depth(): number {
    return this.container?.depth ?? 1;
  }

  get shown(): number {
    return (this.container?.entries ?? []).reduce((sum, { vis }) => sum + vis, 0);
  }

  /** {@link Dead}, {@link Moved} */
  async descend(
    want: readonly (readonly [string, string])[],
    solid: readonly (readonly [string, string])[] = want,
    since?: bigint,
  ): Promise<Hit[]> {
    if (this.#top.entries.length === 0) {
      const empty: Hit = {
        k: Keys.FIRST,
        lo: Keys.MIN,
        hi: undefined,
        id: undefined,
        n: 0,
        vis: 0,
        u: 0,
        offset: 0,
        units: 0,
      };
      this.#top.pages.set(0, empty);
      this.#hits = [empty];
      return this.#hits;
    }
    const hits: Hit[] = [];
    let level = [this.#top];
    while (level.length > 0) {
      const next: Visit[] = [];
      const loads: Promise<void>[] = [];
      for (const node of level) {
        let offset = node.offset;
        let units = node.units;
        node.entries.forEach((entry, at) => {
          const lo = at === 0 ? node.lo : entry.k;
          const hi = node.entries[at + 1]?.k ?? node.hi;
          const [before, unit] = [offset, units];
          offset += entry.vis;
          units += entry.u;
          const moved = since !== undefined && (typeof entry.ts !== "bigint" || entry.ts >= since);
          if (!moved && !overlaps(want, lo, hi)) return;
          if (living(entry) === 0 && !overlaps(solid, lo, hi)) {
            hits.push({
              k: entry.k,
              lo,
              hi,
              id: entry.id,
              n: entry.n,
              vis: 0,
              u: 0,
              offset: before,
              units: unit,
              stub: true,
              body: EMPTY,
            });
            return;
          }
          if (node.level === 1) {
            const hit: Hit = {
              k: entry.k,
              lo,
              hi,
              id: entry.id,
              n: entry.n,
              vis: entry.vis,
              u: entry.u,
              offset: before,
              units: unit,
            };
            node.pages.set(at, hit);
            hits.push(hit);
            return;
          }
          loads.push(
            this.#node(entry.id).then((doc) => {
              const kid: Visit = {
                id: doc._id,
                entries: doc.entries,
                lo,
                hi,
                offset: before,
                units: unit,
                level: node.level - 1,
                kids: new Map(),
                pages: new Map(),
              };
              node.kids.set(at, kid);
              next.push(kid);
            }),
          );
        });
      }
      await Promise.all(loads);
      level = next;
    }
    this.#hits = hits.sort((a, b) => (a.lo < b.lo ? -1 : 1));
    return this.#hits;
  }

  /** {@link Dead} */
  async buried(after: string, limit: number): Promise<Hit[]> {
    const hits: Hit[] = [];
    const walk = async (node: Visit): Promise<void> => {
      let offset = node.offset;
      let units = node.units;
      for (const [at, entry] of node.entries.entries()) {
        if (hits.length >= limit) return;
        const lo = at === 0 ? node.lo : entry.k;
        const hi = node.entries[at + 1]?.k ?? node.hi;
        const [before, unit] = [offset, units];
        offset += entry.vis;
        units += entry.u;
        if (living(entry) === entry.vis || (hi !== undefined && hi <= after)) continue;
        if (node.level === 1) {
          if (entry.k <= after) continue;
          const hit: Hit = {
            k: entry.k,
            lo,
            hi,
            id: entry.id,
            n: entry.n,
            vis: entry.vis,
            u: entry.u,
            offset: before,
            units: unit,
          };
          node.pages.set(at, hit);
          hits.push(hit);
          continue;
        }
        const doc = await this.#node(entry.id);
        const kid: Visit = {
          id: doc._id,
          entries: doc.entries,
          lo,
          hi,
          offset: before,
          units: unit,
          level: node.level - 1,
          kids: new Map(),
          pages: new Map(),
        };
        node.kids.set(at, kid);
        await walk(kid);
      }
    };
    await walk(this.#top);
    return hits;
  }

  async #node(id: string): Promise<Doc<"fieldNodes">> {
    const cached = this.read.nodes.get(id);
    if (cached !== undefined) return await cached;
    const read = (async () => {
      const held = this.db.normalizeId("fieldNodes", id);
      const doc = held === null ? null : await this.db.get("fieldNodes", held);
      return doc ?? NODE_FIRST();
    })();
    this.read.nodes.set(id, read);
    return await read;
  }

  async #body(id: string): Promise<string> {
    const cached = this.read.bodies.get(id);
    if (cached !== undefined) return await cached;
    const read = (async () => {
      const held = this.db.normalizeId("fieldPages", id);
      const doc = held === null ? null : await this.db.get("fieldPages", held);
      return doc?.body ?? NODE_FIRST();
    })();
    this.read.bodies.set(id, read);
    return await read;
  }

  async key(rank: number): Promise<string> {
    let entries = this.container?.entries ?? [];
    if (entries.length === 0) return Keys.FIRST;
    let left = rank;
    for (let level = this.depth; ; level--) {
      let chosen = entries[entries.length - 1];
      for (const entry of entries) {
        chosen = entry;
        if (left < entry.vis) break;
        left -= entry.vis;
      }
      if (chosen === undefined) return Keys.FIRST;
      if (level === 1) return chosen.k;
      entries = (await this.#node(chosen.id)).entries;
    }
  }

  /** The page holding `key`, or with `before` the page whose keys end at it. */
  async page(key: string, before: boolean): Promise<Hit | undefined> {
    let entries: readonly Entry[] = this.#top.entries;
    let lo = Keys.MIN;
    let hi: string | undefined;
    let offset = 0;
    let units = 0;
    for (let level = this.depth; ; level--) {
      let at = -1;
      for (const [index, { k }] of entries.entries()) {
        const start = index === 0 ? lo : k;
        if (before ? start >= key : start > key) break;
        at = index;
      }
      const entry = entries[at];
      if (entry === undefined) return undefined;
      for (const { vis, u } of entries.slice(0, at)) {
        offset += vis;
        units += u;
      }
      lo = at === 0 ? lo : entry.k;
      hi = entries[at + 1]?.k ?? hi;
      if (level === 1)
        return {
          k: entry.k,
          lo,
          hi,
          id: entry.id,
          n: entry.n,
          vis: entry.vis,
          u: entry.u,
          offset,
          units,
        };
      entries = (await this.#node(entry.id)).entries;
    }
  }

  async load(hits: readonly Hit[]): Promise<void> {
    await Promise.all(
      hits.map(async (hit) => {
        if (hit.body !== undefined) return;
        if (hit.id === undefined) {
          hit.body = EMPTY;
          return;
        }
        hit.body = await this.#body(hit.id);
      }),
    );
  }

  async rewrite(db: MutationCtx["db"], garbage: string[], slot: string): Promise<Container> {
    let entries = await this.#rebuild(db, this.#top, garbage);
    let depth = this.depth;
    while (entries.length > FAN) {
      entries = await this.#split(db, entries, depth, entries[0]?.k ?? Keys.FIRST);
      depth++;
    }
    return { slot, depth, entries: [...entries] };
  }

  async #rebuild(db: MutationCtx["db"], node: Visit, garbage: string[]): Promise<readonly Entry[]> {
    const replaced = new Map<number, readonly Entry[]>();
    for (const [at, kid] of node.kids) {
      const entries = await this.#rebuild(db, kid, garbage);
      if (entries !== kid.entries) replaced.set(at, entries);
    }
    for (const [at, hit] of node.pages)
      if (hit.replace !== undefined) replaced.set(at, hit.replace);
    if (replaced.size === 0) return node.entries;
    const seeded = node.entries.length === 0 ? (replaced.get(0) ?? []) : [];
    const entries = [
      ...seeded,
      ...node.entries.flatMap((entry, at) => replaced.get(at) ?? [entry]),
    ];
    if (node.id === undefined) return entries;
    garbage.push(node.id);
    return await this.#split(db, entries, node.level, node.entries[0]?.k ?? Keys.FIRST);
  }

  async #split(
    db: MutationCtx["db"],
    entries: readonly Entry[],
    level: number,
    first: string,
  ): Promise<Entry[]> {
    const parts = Math.ceil(entries.length / FAN);
    const out: Entry[] = [];
    for (let part = 0; part < parts; part++) {
      const chunk = entries.slice(
        Math.floor((part * entries.length) / parts),
        Math.floor(((part + 1) * entries.length) / parts),
      );
      const id = await db.insert("fieldNodes", { field: this.field, level, entries: chunk });
      out.push({
        k: part === 0 ? first : (chunk[0]?.k ?? first),
        id,
        n: chunk.reduce((sum, { n }) => sum + n, 0),
        vis: chunk.reduce((sum, { vis }) => sum + vis, 0),
        u: chunk.reduce((sum, { u }) => sum + u, 0),
        live: chunk.reduce((sum, entry) => sum + living(entry), 0),
        ts: chunk.reduce<Entry["ts"]>(
          (latest, { ts }) =>
            typeof latest !== "bigint" || typeof ts !== "bigint"
              ? db.vars.commitTs
              : ts > latest
                ? ts
                : latest,
          0n,
        ),
      });
    }
    return out;
  }
}
