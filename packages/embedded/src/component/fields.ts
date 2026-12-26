import { Rows as Keyed } from "../lib/rows";
import type { RegisteredMutation } from "convex/server";
import { ConvexError, type Infer, v, type Value } from "convex/values";
import { rootedValidator } from "./roots";

import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import { Row } from "../sequence/fold/row";
import { Writer } from "../sequence/writer";
import { ReplicaName } from "./replicaname";
import type { Kind } from "../sequence/schema";
import { internalQuery, mutation, type MutationCtx, query, type QueryCtx } from "./server";
import { Pass } from "./pass";
import { Cross } from "./crossing";
import { handlesValidator } from "./handles";
import type { CrossAsk, CrossReply } from "../server/batch";
import { rowValidator } from "../schema/embedded";
import { Stamp } from "./stamp";
import { Keyrings } from "./keyring";
import { Signers } from "./signers";
import type { Era } from "../sequence/room/rank";
import type { Usage } from "../lib/limit";
import { hostedFields, hostedFieldValidator, hostingFieldValidator, owedValidator } from "./chunks";
import { followFields, tailsValidator } from "./sequenced/answers";
import { Capabilities } from "./sequenced/capabilities";
import { Collect } from "./sequenced/collect";
import { type Begun, Controls } from "./sequenced/controls";
import { Rows } from "./sequenced/dropped";
import { type Cut, cutValidator } from "./sequenced/cut";
import { Field, STATE_SCALARS } from "./sequenced/field";
import {
  Lineage,
  type Named,
  namedValidator,
  type Placed,
  type Positions,
  positionsValidator,
} from "./sequenced/lineage";
import { Meter, readValidator } from "./meter";
import {
  closedRow,
  logAffords,
  logFeed,
  logFirst,
  stamp,
  logDot,
  logPrior,
  logRanged,
  logSeed,
  logWithin,
} from "./sequenced/log";
import { Render } from "./sequenced/render";
import { Receipts } from "./sequenced/receipts";
import { Replicas } from "./sequenced/replicas";
import { Senders, sendersValidator } from "./senders";
import { Secret } from "./sequenced/secret";
import { Display } from "./sequenced/display";
import { Tail, tailValidator } from "./sequenced/tail";
import { ownerValidator, stepValidator } from "./pushed";
import { View } from "./sequenced/view";
import { Author } from "./sequenced/author";
import type {
  Adopted,
  Collected,
  Dead,
  Faithful,
  Hold,
  Hosted,
  Owed,
  Seeded,
  Settled,
  Snapshot,
  Stated,
  Wedged,
  Outrun,
  Entrusted,
} from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Compared } from "../../../../docs/spec/fields/cost.yaml";
import type { CapabilityRefused, Tail as TailLaw } from "../../../../docs/spec/fields/feeds.yaml";
import type { Unhosted } from "../../../../docs/spec/fields/lineage.yaml";
import type { Calls, Runs, Transport } from "../../../../docs/spec/mutations/replay.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";

export const experimental_reuseContext = true;

const NOTHING = hashValue(Domain.PLAIN, null);

const askValidator = () =>
  v.object({
    field: v.string(),
    kind: v.any(),
    tail: v.optional(tailValidator()),
    row: v.optional(v.bytes()),
    dot: v.optional(v.object({ writer: v.bytes(), counter: v.number() })),
    owner: v.optional(rowValidator()),
    at: v.optional(v.int64()),
    framed: v.optional(v.literal(true)),
    /** {@link Entrusted} */
    entrusted: v.optional(
      v.object({
        identity: v.optional(v.string()),
        owner: ownerValidator(),
        cap: v.optional(v.string()),
        upTo: v.optional(v.int64()),
      }),
    ),
    holds: v.optional(
      v.object({
        digest: v.string(),
        seed: v.optional(v.string()),
        carried: v.optional(
          v.object({ value: v.optional(v.any()), ids: v.optional(v.array(positionsValidator())) }),
        ),
      }),
    ),
  });

const seenValidator = () =>
  v.object({
    tail: tailValidator(),
    started: v.boolean(),
    cuts: v.array(cutValidator()),
    through: v.optional(v.array(cutValidator())),
    full: v.boolean(),
    digest: v.optional(v.string()),
    unstated: v.boolean(),
    lagged: v.boolean(),
    below: v.boolean(),
    /** {@link Unplaced} */
    unplaced: v.optional(v.literal(true)),
    rendered: v.optional(v.array(cutValidator())),
    read: v.optional(readValidator()),
    adopted: v.optional(stepValidator()),
    differs: v.optional(v.literal(true)),
    unseeded: v.optional(v.literal(true)),
    named: v.optional(v.array(namedValidator())),
    handed: v.optional(tailValidator()),
    chained: v.optional(v.literal(true)),
    /** {@link Entrusted} */
    ungranted: v.optional(v.literal(true)),
  });

/**
 * {@link Outrun}: whether the field's first state is not the seed of the value whose digest
 * `seed` is, which a device's rows on a field it inserted are keyed on: a log's first row the
 * deployment's of that digest, or, the log holding none, a field no write started whose row (or
 * this call's adoption of it) holds that value.
 */
const unseeding = async (
  db: QueryCtx["db"],
  opened: Field,
  seed: string,
  held: string,
): Promise<{ unseeded?: true }> => {
  const first = await logFirst(db, opened.ref);
  const seeded =
    first === undefined ? opened.root === null && (opened.digest ?? held) === seed : first === seed;
  return seeded ? {} : { unseeded: true };
};

/** `framed` asks the record's row applied at its frontier, where a restore's device built its
 * edit, in place of the head ({@link Patch}); a floor past the frontier answers it below. */
export const viewed = async (
  ctx: Pick<QueryCtx, "db" | "meta">,
  entered: boolean,
  { field, kind, tail, row, dot, at, framed, holds }: Infer<ReturnType<typeof askValidator>>,
  inserting: ReadonlySet<string>,
  started?: Begun,
): Promise<Infer<ReturnType<typeof seenValidator>>> => {
  const snapshot = ctx.meta.getSnapshotTs();
  const quiet =
    row === undefined &&
    dot !== undefined &&
    started !== undefined &&
    (await new Controls(ctx.db).shows(
      started,
      field,
      new Writer(new Uint8Array(dot.writer)).hex,
      dot.counter,
    ));
  const opened = await Field.open(
    ctx.db,
    field,
    kind,
    snapshot,
    Tail.decode(tail),
    entered,
    quiet ? new Set() : started?.fields,
  );
  // A field never started holds no row (log.yaml, Started), and one its writer left nothing
  // unshown in before the record is shown at its head (Reads): either reads as the row holds it.
  if (row === undefined && opened.root === null)
    return {
      tail: opened.tail.delta,
      started: quiet,
      cuts: [],
      full: false,
      unstated: false,
      lagged: false,
      below: false,
    };
  const unseeded =
    holds?.seed === undefined ? {} : await unseeding(ctx.db, opened, holds.seed, holds.digest);
  const differs = holds !== undefined && (opened.digest ?? NOTHING) !== holds.digest;
  if (differs && (!entered || holds.carried === undefined))
    return {
      tail: opened.tail.delta,
      started: opened.root !== null,
      cuts: [],
      full: false,
      unstated: false,
      lagged: false,
      below: false,
      differs,
      ...unseeded,
    };
  const placed =
    !differs || holds.carried === undefined
      ? []
      : Lineage.placed(holds.carried.value, holds.carried.ids ?? []);
  const unhosted =
    placed.length === 0
      ? undefined
      : await unhosting(ctx.db, opened, placed, placed, holds?.digest);
  const pairs = placed.map(({ table, id }, at) => ({
    table,
    id,
    lineage: unhosted?.lineages[at] ?? id,
  }));
  const of = new Keyed<string>();
  for (const { table, id, lineage } of pairs) of.set(table, id, lineage);
  const carried =
    unhosted === undefined
      ? holds?.carried?.value
      : Lineage.rewrite(holds?.carried?.value, placed, (table, id) => of.get(table, id) ?? id);
  const { step: adopted, strays } =
    differs && holds !== undefined
      ? await Author.adoption(opened, carried, holds.digest, stamp(snapshot), snapshot, entered)
      : { step: undefined, strays: [] };
  const held =
    adopted === undefined
      ? opened
      : await Field.open(ctx.db, field, kind, snapshot, opened.tail, entered);
  const decoded = row === undefined ? undefined : Row.decode(new Uint8Array(row));
  const prior =
    decoded === undefined ? undefined : await logPrior(ctx.db, field, decoded, held.tail.rows);
  const lagged =
    decoded !== undefined &&
    new View(decoded.frontier).get(decoded.writer.hex) > (prior?.counter ?? 0);
  const base = {
    ...unseeded,
    lagged,
    started: held.root !== null || adopted !== undefined,
    ...(adopted === undefined ? {} : { adopted }),
    full: held.scalars > STATE_SCALARS,
    ...(held.digest === undefined ? {} : { digest: held.digest }),
  };
  const answer = async (
    moved: Cut[],
    more: {
      unstated?: true;
      below?: true;
      unplaced?: true;
      through?: Cut[];
      rendered?: Cut[];
    } = {},
  ) => {
    const cuts = [...strays, ...moved];
    const rest = {
      ...more,
      ...(more.through === undefined ? {} : { through: [...strays, ...more.through] }),
      ...(more.rendered === undefined ? {} : { rendered: [...strays, ...more.rendered] }),
    };
    const minted = Lineage.minting(
      Lineage.values([...cuts, ...(rest.through ?? []), ...(rest.rendered ?? [])]),
    );
    const named = await new Lineage(ctx.db).pairs(
      [...minted.keys()].filter((lineage) => !inserting.has(lineage)),
    );
    return {
      ...base,
      ...(named.length === 0 ? {} : { named }),
      tail: held.tail.delta,
      cuts,
      unstated: rest.unstated === true,
      below: rest.below === true,
      ...(rest.through === undefined ? {} : { through: rest.through }),
      ...(rest.rendered === undefined ? {} : { rendered: rest.rendered }),
    };
  };
  if (decoded === undefined) {
    if (dot === undefined)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a field view names neither a row nor a record",
      });
    const head = await held.head(new Writer(new Uint8Array(dot.writer)).hex, dot.counter);
    return head === undefined ? answer([], { below: true }) : answer(head.cuts);
  }
  const pushed = closedRow(decoded, prior);
  const stated = new View(pushed.frontier);
  if (await held.unstated(stated, pushed.writer.hex)) return answer([], { unstated: true });
  if (framed === true) {
    if (held.below(stated, logRanged(pushed))) return answer([], { below: true });
    const past = stated.copy;
    past.raise(pushed.writer.hex, pushed.counter);
    const through = await held.through(past, pushed);
    return through === undefined ? answer([], { below: true }) : answer([], { through });
  }
  const head = await held.head(pushed.writer.hex, pushed.counter, pushed);
  if (head === undefined) return answer([], { below: true });
  const { view, cuts } = head;
  const past = view.copy;
  past.raise(pushed.writer.hex, pushed.counter);
  const through = await held.through(past, pushed);
  if (through === undefined) return answer(cuts, { below: true, unplaced: true });
  if (!entered && at !== snapshot) return answer(cuts, { through });
  return answer(cuts, { through, rendered: through });
};

/** {@link Stated}, {@link Faithful}, {@link Adopted}, {@link Dead}, {@link Settled}, {@link Runs} */
export const view = query({
  get args() {
    return {
      entered: v.boolean(),
      fields: v.array(askValidator()),
      inserting: v.array(v.string()),
    };
  },
  get returns() {
    return v.object({ fields: v.array(seenValidator()), ended: v.optional(v.string()) });
  },
  handler: async (ctx, { entered, fields, inserting }) => {
    const seen: Infer<ReturnType<typeof seenValidator>>[] = [];
    const own = new Set(inserting);
    // An entered view reads in its push's transaction, where the row's control a fold writes must
    // not be read (docs/spec/fields/log.yaml, Reads): it is asked a field beside only where the
    // stale view found its writer's rows unshown, and opens it whole.
    const started = entered
      ? []
      : await new Controls(ctx.db).started(fields.map(({ owner }) => owner));
    let before = Meter.UNREAD;
    let capabilities: Capabilities | undefined;
    /** {@link Entrusted} */
    const ungranted = async ({ entrusted }: (typeof fields)[number]) => {
      if (entrusted === undefined) return undefined;
      capabilities ??= new Capabilities(await Secret.find(ctx.db));
      const { identity, owner, cap, upTo } = entrusted;
      return capabilities.refusal(identity, owner, upTo, cap) === undefined
        ? undefined
        : {
            tail: new Tail().delta,
            started: false,
            cuts: [],
            full: false,
            unstated: false,
            lagged: false,
            below: false,
            ungranted: true as const,
          };
    };
    for (const [at, ask] of fields.entries()) {
      const answered =
        (await ungranted(ask)) ?? (await viewed(ctx, entered, ask, own, started[at]));
      if (entered) {
        seen.push(answered);
        continue;
      }
      const after = await Meter.read(ctx.meta);
      seen.push({
        ...answered,
        read: {
          databaseQueries: after.databaseQueries - before.databaseQueries,
          documentsRead: after.documentsRead - before.documentsRead,
          bytesRead: after.bytesRead - before.bytesRead,
        },
      });
      before = after;
    }
    return { fields: seen };
  },
});

/** {@link Snapshot}; docs/spec/sync/push.yaml, Chained */
export const snapshot = internalQuery({
  get args() {
    return {
      signers: v.array(
        v.object({
          room: v.string(),
          anchor: v.number(),
          log: v.string(),
          account: v.number(),
          device: v.number(),
        }),
      ),
    };
  },
  get returns() {
    return v.object({
      signers: v.array(
        v.union(
          v.null(),
          v.object({
            key: v.bytes(),
            era: v.object({ successions: v.number(), removals: v.number() }),
          }),
        ),
      ),
      at: v.int64(),
    });
  },
  handler: async (ctx, { signers }) => {
    const found = new Signers(ctx);
    const meter = new Meter(ctx);
    const keys: ({ key: ArrayBuffer; era: Era } | null)[] = [];
    // docs/spec/runtime/meta.yaml, Uncharged
    let costliest: Partial<Usage> = {};
    for (const named of signers) {
      const metrics = await meter.metrics();
      if (keys.length > 0 && Meter.short(metrics, costliest) !== undefined) break;
      const signer = await found.find(named);
      keys.push(signer === undefined ? null : { key: signer.key.slice().buffer, era: signer.era });
      costliest = Meter.most(costliest, Meter.usage(metrics), await meter.used());
    }
    return { signers: keys, at: ctx.meta.getSnapshotTs() };
  },
});

const hostedValidator = () =>
  v.union(
    v.object({ kind: v.literal("reset") }),
    v.object({ kind: v.literal("owed"), index: v.number() }),
    /** docs/spec/fields/sealed.yaml, Rooted */
    v.object({ kind: v.literal("refused"), at: v.number() }),
    v.object({
      kind: v.literal("hosted"),
      held: v.array(hostedFieldValidator()),
    }),
  );

/** {@link Hosted}, {@link Calls}, {@link Snapshot}, {@link Settled} */
export const hosted = mutation({
  get args() {
    return {
      /** docs/spec/fields/sealed.yaml, Rooted */
      audiences: v.array(
        v.object({ table: v.string(), row: v.string(), refuse: v.array(rootedValidator()) }),
      ),
      /** {@link Hold} */
      held: v.array(hostingFieldValidator()),
      owed: owedValidator(),
      handles: v.optional(handlesValidator()),
      /** {@link Collected} */
      dropped: v.optional(v.bytes()),
      /** docs/spec/sync/keys.yaml, Withheld; docs/spec/fields/sealed.yaml, Audience */
      senders: sendersValidator(),
      /** docs/spec/sync/keys.yaml, Resealed */
      principal: v.optional(v.string()),
    };
  },
  get returns() {
    return hostedValidator();
  },
  handler: async (
    ctx,
    { audiences, held, owed, handles, dropped, senders, principal },
  ): Promise<Infer<ReturnType<typeof hostedValidator>>> => {
    if (senders !== undefined) await new Senders(ctx).hosted(senders, principal);
    if (dropped !== undefined) await collected(ctx, dropped);
    if (audiences.length === 0 && held.length === 0) return { kind: "hosted", held: [] };
    const keyrings = new Keyrings(ctx);
    for (const [at, { table, row, refuse }] of audiences.entries())
      if (refuse.includes(await keyrings.rooted(table, row))) return { kind: "refused", at };
    if (!(await Stamp.stands(ctx, handles))) {
      const reminting = await Stamp.reminting(ctx.db);
      return reminting === undefined
        ? { kind: "reset" }
        : { kind: "owed", index: reminting.index ?? 0 };
    }
    return { kind: "hosted", held: await hostedFields(ctx, held, owed) };
  },
});

/** {@link Seeded}, {@link Capability} */
export const seed = mutation({
  get args() {
    return {
      identity: v.optional(v.string()),
      writes: v.array(
        v.object({
          field: v.string(),
          owner: ownerValidator(),
          cap: v.optional(v.string()),
          upTo: v.optional(v.int64()),
          named: v.string(),
          proof: v.optional(
            v.object({
              kind: v.any(),
              value: v.optional(v.any()),
              heads: v.array(positionsValidator()),
              digest: v.string(),
            }),
          ),
        }),
      ),
    };
  },
  get returns() {
    return v.array(
      v.object({ field: v.string(), cap: v.string(), upTo: v.int64(), seeded: v.boolean() }),
    );
  },
  handler: async (ctx, { identity, writes }) => {
    await Stamp.admit(ctx);
    const minted = await Secret.find(ctx.db);
    if (minted === undefined) {
      await Secret.open(ctx.db);
      return [];
    }
    const capabilities = new Capabilities(minted);
    const snapshot = ctx.meta.getSnapshotTs();
    const writing = new Author(ctx.db, snapshot);
    const out = [];
    for (const { field, owner, cap, upTo, named, proof: handed } of writes) {
      const held = capabilities.check(identity, owner, upTo, cap);
      const proof =
        handed === undefined ? undefined : await proving(ctx.db, field, named, handed, snapshot);
      const holds = proof?.digest ?? named;
      if (!holds.startsWith(held.disclosed)) continue;
      const seed = await logSeed(ctx.db, field, holds);
      const later = seed !== undefined && seed > held.upTo ? seed : held.upTo;
      if (proof === undefined) {
        if (seed !== undefined)
          out.push({
            field,
            cap: capabilities.cap(identity, owner, later, held.disclosed),
            upTo: later,
            seeded: false,
          });
        continue;
      }
      const { kind, digest, opened } = proof;
      const seeded = opened.root === null;
      if (seeded)
        await writing.adopt(
          { field, owner, kind, started: false },
          await proof.seeding(),
          digest,
          undefined,
          snapshot,
        );
      const bound = seeded ? snapshot : later;
      out.push({
        field,
        cap: capabilities.cap(identity, owner, bound, held.disclosed),
        upTo: bound,
        seeded,
      });
    }
    return out;
  },
});

/** {@link Hold}, {@link Calls}, {@link Transport} */
export const push: RegisteredMutation<"public", CrossAsk, Promise<CrossReply>> = mutation({
  get args() {
    return { request: v.any() };
  },
  get returns() {
    return v.any();
  },
  handler: async (ctx, { request }) => {
    if (!("forwarded" in request)) return await new Cross(ctx, request).run();
    // docs/spec/storage/outbox.md, Twice
    const { replicaId, mutationId, next, epoch, outcome } = request.forwarded;
    const { hex: writer } = ReplicaName.held(replicaId).writer;
    const row = await Replicas.row(ctx.db, writer);
    const forward = { writer, forwarded: mutationId, next };
    const told = await Receipts.told(ctx.db, row, forward);
    if (told !== undefined) return { kept: told };
    if (epoch !== undefined && (await new Stamp(ctx.db).moved(epoch)))
      return { kept: "moved" as const };
    await Receipts.keep(ctx.db, row, forward, outcome);
    return { kept: null };
  },
});

/** {@link Collected} */
export const collect = mutation({
  get args() {
    return {
      rows: v.bytes(),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { rows }) => {
    await collected(ctx, rows);
    return null;
  },
});

/** {@link Collected} */
async function collected(ctx: MutationCtx, rows: ArrayBuffer): Promise<void> {
  const dropped = Rows.decode(rows);
  if (dropped === undefined)
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", "collect: rows are not a list of rows");
  await new Collect(ctx).start(new Pass(ctx), dropped);
}

/** {@link TailLaw}, {@link CapabilityRefused} */
export const tails = query({
  get args() {
    return {
      identity: v.optional(v.string()),
      fields: v.array(
        v.object({
          owner: v.object({ table: v.string(), rowId: v.string(), name: v.string() }),
          ...followFields(),
        }),
      ),
      room: v.object({ bytes: v.number(), documents: v.number(), ranges: v.number() }),
    };
  },
  get returns() {
    return tailsValidator();
  },
  handler: async (ctx, { identity, fields, room }) => {
    const capabilities = await Capabilities.open(ctx.db);
    const lineage = new Lineage(ctx.db);
    let left = logWithin(room);
    let stopped = false;
    const out: Infer<ReturnType<typeof tailsValidator>> = [];
    for (const { owner, field, cap, upTo: capped, cursor, own, bound } of fields) {
      /** {@link CapabilityRefused} */
      const refusal = capabilities.refusal(identity, owner, capped, cap);
      if (refusal !== undefined || capped === undefined) {
        out.push({ field, refusal: refusal ?? "capabilityMissing" });
        continue;
      }
      const upTo = bound !== undefined && bound < capped ? bound : capped;
      stopped ||= !logAffords(left);
      if (stopped) {
        out.push({ field, rows: [], prefix: 0, cursor, more: true, named: [], upTo });
        continue;
      }
      const showing = new Display(ctx.db, field);
      const fed = await logFeed(ctx.db, field, cursor, upTo, showing, left);
      left = fed.left;
      stopped = fed.more;
      out.push({
        field,
        rows: fed.rows,
        prefix: fed.prefix,
        cursor: fed.past,
        more: fed.more,
        named: await lineage.pairs(fed.values),
        upTo,
        ...(fed.diverged === undefined ? {} : { diverged: fed.diverged }),
        ...(own === undefined
          ? {}
          : { shown: await showing.get(ReplicaName.held(own).writer.hex) }),
      });
    }
    return out;
  },
});

/** {@link Calls}; {@link Compared}: the render leaves the row unmoved where the values are equal. */
/** {@link Unhosted}: each of `rows`' lineage, where the row's value is `held` rendered when its digest is `digest`. */
const unhosting = async (
  db: QueryCtx["db"],
  held: Field | null,
  rows: readonly { table: string; id: string }[],
  heads: readonly Placed[],
  digest: string | undefined,
): Promise<{ named: Named[]; lineages: string[] }> => {
  const value = held === null || held.root === null ? undefined : await Render.ids(held);
  const lineage = new Lineage(db);
  const named = value === undefined ? [] : await lineage.pairs([value]);
  const paired = new Keyed<string>();
  for (const { table, id, lineage: of } of named) paired.set(table, id, of);
  const current =
    value !== undefined && held !== null && digest === held.digest && Lineage.aligned(held.kind);
  const known = await lineage.unhosted(
    current ? value : undefined,
    current ? heads : [],
    rows.filter(({ table, id }) => !paired.has(table, id)),
  );
  const lineages = rows.map(({ table, id }) => paired.get(table, id) ?? known.get(table, id) ?? id);
  return { named, lineages };
};

/** {@link Unhosted}: `value` as the field's groups hold it, each id it places by its lineage. */
const lineaged = async (
  db: QueryCtx["db"],
  field: Field,
  value: Value | undefined,
  placed: readonly Placed[],
  digest: string,
): Promise<Value | undefined> => {
  if (placed.length === 0) return value;
  const { lineages } = await unhosting(db, field, placed, placed, digest);
  const of = new Keyed<string>();
  for (const [at, { table, id }] of placed.entries()) of.set(table, id, lineages[at] ?? id);
  return Lineage.rewrite(value, placed, (table, id) => of.get(table, id) ?? id);
};

/**
 * {@link Seeded}: the field `handed` proves `named` for, opened, with the value it seeds; the value
 * is unhosted only where `named` is its lineage digest or the field has no root to seed.
 */
const proving = async (
  db: QueryCtx["db"],
  field: string,
  named: string,
  handed: { kind: Kind; value?: Value; heads: readonly Positions[]; digest: string },
  snapshot: bigint,
) => {
  const placed = Lineage.placed(handed.value, handed.heads);
  if (named !== handed.digest && placed.length === 0) return undefined;
  const opened = await Field.open(db, field, handed.kind, snapshot);
  const unhost = async () => await lineaged(db, opened, handed.value, placed, handed.digest);
  if (named === handed.digest) return { ...handed, opened, seeding: unhost };
  const value = await unhost();
  return named === hashValue(Domain.PLAIN, value ?? null)
    ? { ...handed, opened, seeding: async () => value }
    : undefined;
};

/** {@link Owed}, {@link Wedged} */
export const owed = query({
  get args() {
    return {
      identity: v.optional(v.string()),
      rows: v.array(v.object({ field: v.string(), replica: v.string(), counter: v.number() })),
    };
  },
  get returns() {
    return v.object({
      owed: v.array(v.number()),
      controls: v.array(
        v.object({
          field: v.string(),
          table: v.string(),
          name: v.string(),
          failure: v.optional(v.string()),
        }),
      ),
    });
  },
  handler: async (ctx, { identity, rows }) => {
    const showing = new Map<string, Display>();
    const ours = new Map<string, boolean>();
    const owed: number[] = [];
    const meter = new Meter(ctx);
    const each = Meter.plus(Meter.LINE, Meter.OWED);
    let read = rows.length;
    for (const [at, { field, replica, counter }] of rows.entries()) {
      if (!(await meter.reserve(each))) {
        read = at;
        for (let unread = at; unread < rows.length; unread += 1) owed.push(unread);
        break;
      }
      const { hex } = ReplicaName.held(replica).writer;
      let held = ours.get(hex);
      if (held === undefined) {
        held = (await Replicas.owned(ctx.db, hex, identity)) !== undefined;
        ours.set(hex, held);
      }
      if (!held) continue;
      const doc = await logDot(ctx.db, field, hex, counter);
      if (doc === null) continue;
      const shows = showing.get(field) ?? new Display(ctx.db, field);
      showing.set(field, shows);
      if (!(await shows.knows(doc))) owed.push(at);
    }
    const controls = [];
    const found = new Controls(ctx.db);
    for (const field of new Set(owed.filter((at) => at < read).map((at) => rows[at]?.field))) {
      if (field === undefined) continue;
      const control = await found.field(field);
      if (control === null) continue;
      const { table, name } = control;
      const failure = Controls.failure(await found.row(table, control.rowId));
      controls.push({ field, table, name, ...(failure ? { failure: failure.message } : {}) });
    }
    return { owed, controls };
  },
});
