import { ConvexError, type Infer, type ObjectType, v, type Value } from "convex/values";

import { Domain } from "../lib/domain";
import { EmbeddedInvariantError, hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import { Row } from "../sequence/fold/row";
import { Writer } from "../sequence/writer";
import { decodeNamed } from "../sequence/room/scope";
import { equalValues } from "../sequence/values";
import type { Kind } from "../sequence/schema";
import {
  type Doc,
  type Id,
  internalQuery,
  mutation,
  type MutationCtx,
  query,
  type QueryCtx,
} from "./server";
import { Keyrings } from "./keyring";
import { internal } from "./_generated/api";
import { Pass } from "./pass";
import { Heads, headsAnswerValidator, headsValidator } from "./chunked/heads";
import { handlesValidator } from "./handles";
import { Reset } from "./reset";
import { Paged, pagedValidator } from "../server/paged";
import { Stamp } from "./stamp";
import {
  admissionValidator,
  admittedValidator,
  answerValidator,
  cursorValidator,
  epochValidator,
  errorValidator,
  judgedValidator,
  keyedValidator,
  tailedValidator,
  type Committed,
} from "./sequenced/answers";
import { envelopeValidator } from "./sequenced/claim";
import { Capabilities } from "./sequenced/capabilities";
import { Collect, droppedValidator } from "./sequenced/collect";
import { type Begun, Controls, type Key } from "./sequenced/controls";
import { Lines, type Logs } from "./sequenced/lines";
import { Folder, ROWS } from "./chunked/fold";
import { ensureKind, kindValidator } from "./chunked/kind";
import { ConvexStore } from "./chunked/store";
import { versionValidator } from "./chunked/version";
import { Fences } from "./sequenced/fences";
import { Rows } from "./sequenced/dropped";
import { type Cut, cutValidator, applyCuts } from "./sequenced/cut";
import { Field, STATE_SCALARS, type Owner } from "./sequenced/field";
import { Insertions } from "./sequenced/insertions";
import { Outcome } from "./outcome";
import {
  Lineage,
  type Named,
  namedValidator,
  type Placed,
  type Positions,
  positionsValidator,
} from "./sequenced/lineage";
import { Meter, readValidator } from "./meter";
import { Spent } from "./spent";
import {
  type Logged,
  ORIGIN,
  CLOSED,
  closedRow,
  decodeLogged,
  logAbove,
  logAffords,
  logBorn,
  logFeed,
  logFirst,
  logFull,
  logPast,
  logPrior,
  logRanged,
  logSeed,
  logWithin,
  pastOrder,
  spelledRow,
} from "./sequenced/log";
import { Render } from "./sequenced/render";
import { Admissions } from "./sequenced/admissions";
import { Receipts } from "./sequenced/receipts";
import { Replicas } from "./sequenced/replicas";
import { type Rendered, Room as Rooms, roomClaimValidator } from "./room";
import { Secret } from "./sequenced/secret";
import { Display } from "./sequenced/display";
import { Tail, type Tailed, tailValidator } from "./sequenced/tail";
import {
  ownerValidator,
  pushedValidator,
  rowValidator,
  stepValidator,
  tailsValidator,
} from "./pushed";
import { View } from "./sequenced/view";
import { type Compiled, stamp, Author } from "./sequenced/author";
import type {
  Adopted,
  Answered,
  Born,
  Collected,
  Control,
  Cursor,
  Dead,
  Deferred,
  Delta,
  Exit,
  Faithful,
  Fence,
  Hold,
  Hosted,
  Idle,
  Owed,
  Seeded,
  Settled,
  Shown,
  Slice,
  Snapshot,
  Spent as SpentLaw,
  Split,
  Unlanded,
  Unmoved,
  Unshown,
  Stated,
  Walk,
  Wedged,
  Woken,
} from "../../../../docs/spec/fields/log.yaml";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Compared } from "../../../../docs/spec/fields/cost.yaml";
import type { Tail as TailLaw } from "../../../../docs/spec/fields/feeds.yaml";
import type { Carried, Unhosted } from "../../../../docs/spec/fields/lineage.yaml";
import type { Admitted, Calls, Held, Runs } from "../../../../docs/spec/mutations/replay.yaml";
import type { Admission, Asked, Resend } from "../../../../docs/spec/mutations/admission.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Replay, Room } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";
import type {
  Departed,
  Ranked,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Folded } from "../../../../docs/spec/sync/reset.md";

export const experimental_reuseContext = true;

const NOTHING = hashValue(Domain.PLAIN, null);

const askValidator = () =>
  v.object({
    field: v.string(),
    kind: v.any(),
    tail: v.optional(tailValidator()),
    row: v.optional(v.bytes()),
    dot: v.optional(v.object({ writer: v.bytes(), counter: v.number() })),
    owner: v.optional(v.object({ table: v.string(), rowId: v.string() })),
    at: v.optional(v.int64()),
    framed: v.optional(v.literal(true)),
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
    rendered: v.optional(v.array(cutValidator())),
    read: v.optional(readValidator()),
    adopted: v.optional(stepValidator()),
    differs: v.optional(v.literal(true)),
    unseeded: v.optional(v.literal(true)),
    named: v.optional(v.array(namedValidator())),
    handed: v.optional(tailValidator()),
    chained: v.optional(v.literal(true)),
  });

/**
 * {@link Unlanded}: whether the field's first state is not the seed of the value whose digest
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
  const of = new Map(pairs.map(({ table, id, lineage }) => [`${table}\u0000${id}`, lineage]));
  const carried =
    unhosted === undefined
      ? holds?.carried?.value
      : Lineage.rewrite(
          holds?.carried?.value,
          placed,
          (table, id) => of.get(`${table}\u0000${id}`) ?? id,
        );
  const adopted =
    differs && holds !== undefined
      ? await Author.adoption(opened, carried, holds.digest, stamp(snapshot))
      : undefined;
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
    cuts: Cut[],
    rest: { unstated?: true; below?: true; through?: Cut[]; rendered?: Cut[] } = {},
  ) => {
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
  if (through === undefined) return answer(cuts, { below: true });
  if (!entered && at !== snapshot) return answer(cuts, { through });
  return answer(cuts, { through, rendered: through });
};

/** {@link Walk} */
export const walk = query({
  get args() {
    return {
      writer: v.bytes(),
      at: v.int64(),
      inserting: v.array(v.string()),
      fields: v.array(
        v.object({
          field: v.string(),
          kind: v.any(),
          digest: v.string(),
          tail: v.optional(tailValidator()),
          owner: v.optional(v.object({ table: v.string(), rowId: v.string() })),
        }),
      ),
      records: v.array(
        v.object({
          counter: v.number(),
          clock: v.number(),
          minted: v.number(),
          seq: v.number(),
          rows: v.array(v.object({ field: v.number(), row: v.optional(v.bytes()) })),
        }),
      ),
    };
  },
  get returns() {
    return v.object({
      records: v.array(
        v.array(
          v.object({
            step: v.array(cutValidator()),
            own: v.array(cutValidator()),
            chained: v.boolean(),
            rendered: v.optional(v.array(cutValidator())),
            tail: v.optional(tailValidator()),
            named: v.optional(v.array(namedValidator())),
            unstarted: v.optional(v.literal(true)),
          }),
        ),
      ),
      read: readValidator(),
      ended: v.optional(v.string()),
    });
  },
  handler: async (ctx, { writer, at, inserting, fields, records }) => {
    const snapshot = ctx.meta.getSnapshotTs();
    const author = new Writer(new Uint8Array(writer));
    const own = new Set(inserting);
    const begun = await Meter.read(ctx.meta);
    const rows = records.map((record) =>
      record.rows.map(({ row }) =>
        row === undefined
          ? undefined
          : Author.admit(row, author, record.counter + 1, record.clock, record.minted, stamp(at)),
      ),
    );
    const spans = new Map<number, { first: Row; last: number; at: number }>();
    const touched = new Map<number, number>();
    const reached = new Map<number, number>();
    for (const [index, record] of records.entries())
      for (const [named, { field }] of record.rows.entries()) {
        if (!touched.has(field)) touched.set(field, index);
        reached.set(field, record.counter + 1);
        const row = rows[index]?.[named];
        if (row === undefined) continue;
        const held = spans.get(field);
        if (held === undefined) spans.set(field, { first: row, last: row.counter, at: index });
        else held.last = row.counter;
      }
    const controls = new Controls(ctx.db);
    const started = await controls.started(fields.map(({ owner }) => owner));
    const opened = await Promise.all(
      fields.map(
        async (
          { field, kind, tail, owner },
          at,
        ): Promise<{
          quiet: boolean;
          held: Field;
          steps: (readonly [View, View])[];
          stepped: number[];
          left: View | undefined;
          again: Field | undefined;
          later: { index: number; closed: Row; seq: number }[];
        }> => {
          const begun = started[at];
          const quiet =
            owner !== undefined &&
            !spans.has(at) &&
            begun !== undefined &&
            (await controls.shows(begun, field, author.hex, reached.get(at) ?? 0));
          return {
            quiet,
            held: await Field.open(
              ctx.db,
              field,
              kind,
              snapshot,
              Tail.decode(tail),
              false,
              quiet ? new Set() : begun?.fields,
            ),
            steps: [],
            stepped: [],
            left: undefined,
            again: undefined,
            later: [],
          };
        },
      ),
    );
    const [prior, logged] = await Promise.all([
      Promise.all(
        [...spans].map(async ([field, { first }]) => {
          const held = opened[field]?.held;
          return [
            field,
            held === undefined
              ? undefined
              : await logPrior(ctx.db, held.ref, first, held.tail.rows),
          ] as const;
        }),
      ).then((pairs) => new Map(pairs)),
      Promise.all(
        [...spans].map(async ([field, { first, last }]) => {
          const ref = fields[field]?.field ?? "";
          const held = await ctx.db
            .query("fieldLog")
            .withIndex("by_dot", (q) =>
              q
                .eq("field", ref)
                .eq("writer", author.hex)
                .gte("counter", first.counter)
                .lte("counter", last),
            )
            .first();
          return held?.counter;
        }),
      ),
    ]);
    const heldAt = Math.min(...logged.map((counter) => counter ?? Number.POSITIVE_INFINITY));
    let ended: string | undefined;
    let ran = 0;
    const renders = new Map<string, { rendered: Cut[]; tail: Tailed }>();
    for (const [index, record] of records.entries()) {
      const admitted: {
        walked: (typeof opened)[number];
        field: number;
        closed?: Row;
        stated?: View;
      }[] = [];
      let why = snapshot === at ? undefined : "snapshot";
      if (why === undefined && record.counter + 1 >= heldAt) why = "logged";
      for (const [named, { field }] of record.rows.entries()) {
        if (why !== undefined) break;
        const walked = opened[field];
        const row = rows[index]?.[named];
        const beside = record.rows[named]?.row === undefined;
        if (walked === undefined || (row === undefined && !beside)) {
          why = "row";
          break;
        }
        const { held } = walked;
        if (
          touched.get(field) === index &&
          (row !== undefined || held.root !== null) &&
          (held.digest ?? NOTHING) !== fields[field]?.digest
        ) {
          why = "differs";
          break;
        }
        if (row === undefined) {
          admitted.push({ walked, field });
          continue;
        }
        const before = prior.get(field);
        const closed = closedRow(row, before);
        const stated = new View(closed.frontier);
        why =
          held.root === null
            ? "unstarted"
            : held.scalars > STATE_SCALARS
              ? "full"
              : new View(row.frontier).get(author.hex) > (before?.counter ?? 0)
                ? "lagged"
                : (await held.unstated(stated, author.hex))
                  ? "unstated"
                  : held.below(stated, logRanged(row))
                    ? "below"
                    : undefined;
        if (why !== undefined) break;
        admitted.push({ walked, field, closed, stated });
      }
      if (why !== undefined) {
        ended = `${index}:${why}`;
        break;
      }
      for (const { walked, field, closed, stated } of admitted) {
        const before = walked.left ?? walked.held.shown;
        const head = before.copy;
        if (closed === undefined || stated === undefined) {
          if (walked.held.root === null) continue;
          head.raise(author.hex, record.counter);
          walked.steps.push([before, head]);
          walked.stepped.push(index);
          walked.left = head;
          continue;
        }
        head.raise(author.hex, stated.get(author.hex));
        const past = head.copy;
        past.raise(author.hex, closed.counter);
        if (walked.again === undefined) {
          const shown = walked.held.shown;
          shown.raise(author.hex, closed.counter);
          const rendered = await walked.held.through(shown, closed);
          if (rendered !== undefined)
            renders.set(`${index}\u0000${field}`, { rendered, tail: walked.held.tail.delta });
          walked.again = walked.held.again();
          walked.again.tail.logged(closed, record.seq, false, true);
        } else walked.later.push({ index, closed, seq: record.seq });
        walked.held.tail.logged(closed, record.seq);
        prior.set(field, closed);
        walked.steps.push([before, head], [head, past]);
        walked.stepped.push(index, index);
        walked.left = past;
      }
      ran += 1;
    }
    const cuts = await Promise.all(
      opened.map(async ({ held, steps }) => await held.walk(steps, author.hex)),
    );
    const unplaced = Math.min(
      ...cuts.flatMap(({ unplaced: step }, field) =>
        step === undefined ? [] : [opened[field]?.stepped[step] ?? 0],
      ),
    );
    if (unplaced < ran) {
      ran = unplaced;
      ended = `${unplaced}:unplaced`;
    }
    const again = new Map<string, Cut[]>();
    for (const [field, walked] of opened.entries()) {
      const shows = walked.again;
      if (shows === undefined || cuts[field]?.chained !== true) continue;
      const later = walked.later.filter(({ index }) => index < ran);
      const steps: (readonly [View, View])[] = [];
      let left = shows.shown;
      for (const { closed, seq } of later) {
        const shown = left.copy;
        shown.raise(author.hex, closed.counter);
        steps.push([left, shown]);
        shows.tail.logged(closed, seq, false, true);
        left = shown;
      }
      shows.tail.shed();
      const rendered = steps.length === 0 ? undefined : await shows.walk(steps, author.hex);
      if (rendered?.chained !== true) continue;
      for (const [at, step] of rendered.cuts.entries()) {
        const record = later[at];
        if (record !== undefined) again.set(`${record.index}\u0000${field}`, step);
      }
    }
    const next = opened.map(() => 0);
    const answered = [];
    for (const [index, { rows: named }] of records.slice(0, ran).entries()) {
      const out = [];
      for (const { field, row } of named) {
        const at = next[field] ?? 0;
        const walked = cuts[field];
        if (row === undefined) {
          const unread = opened[field]?.held.root === null;
          const unstarted = unread && opened[field]?.quiet !== true;
          next[field] = unread ? at : at + 1;
          const step = unread ? [] : (walked?.cuts[at] ?? []);
          const minted = Lineage.minting(Lineage.values(step));
          const pairs = await new Lineage(ctx.db).pairs(
            [...minted.keys()].filter((lineage) => !own.has(lineage)),
          );
          out.push({
            step,
            own: [],
            chained: walked?.chained === true,
            ...(pairs.length === 0 ? {} : { named: pairs }),
            ...(unstarted ? { unstarted: true as const } : {}),
          });
          continue;
        }
        next[field] = at + 2;
        const step = walked?.cuts[at] ?? [];
        const moved = walked?.cuts[at + 1] ?? [];
        const render = renders.get(`${index}\u0000${field}`);
        const later = again.get(`${index}\u0000${field}`);
        const rendered = render?.rendered ?? later;
        const minted = Lineage.minting(Lineage.values([...step, ...moved, ...(rendered ?? [])]));
        const pairs = await new Lineage(ctx.db).pairs(
          [...minted.keys()].filter((lineage) => !own.has(lineage)),
        );
        out.push({
          step,
          own: moved,
          chained: walked?.chained === true,
          ...(render === undefined ? {} : render),
          ...(later === undefined ? {} : { rendered: later }),
          ...(pairs.length === 0 ? {} : { named: pairs }),
        });
      }
      answered.push(out);
    }
    const read = await Meter.read(ctx.meta);
    return {
      records: answered,
      read: {
        databaseQueries: read.databaseQueries - begun.databaseQueries,
        documentsRead: read.documentsRead - begun.documentsRead,
        bytesRead: read.bytesRead - begun.bytesRead,
      },
      ...(ended === undefined ? {} : { ended }),
    };
  },
});

/** {@link Stated}, {@link Faithful}, {@link Adopted}, {@link Dead}, {@link Delta}, {@link Runs} */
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
    for (const [at, ask] of fields.entries()) {
      const answered = await viewed(ctx, entered, ask, own, started[at]);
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

const loggedAnswerValidator = () =>
  v.object({
    ...answerValidator().fields,
    rendered: v.array(
      v.object({
        field: v.string(),
        cuts: v.array(cutValidator()),
        log: v.string(),
        passed: v.boolean(),
        digest: v.optional(v.string()),
      }),
    ),
    tails: v.array(v.object({ field: v.string(), tail: tailValidator() })),
    born: pagedValidator(v.string()),
    admission: admissionValidator(),
  });

type Pushed = Infer<ReturnType<typeof pushedValidator>>;

/** {@link Ranked}; {@link Departed} */
interface Framed {
  readonly frames: Awaited<ReturnType<Rooms["admit"]>>;
  readonly at: (table: string, rowId: string) => ArrayBuffer | undefined;
  readonly arrives: (table: string, rowId: string) => boolean;
}

/**
 * {@link Ranked}, {@link SupersededLaw}, {@link Audience}: a record's room frames verified and kept,
 * its late sealed write refused where its row moved, and, where every write it makes is a standing
 * claimed cell, the record refused `superseded`. A row's frame is the one of its row's room, else
 * the record's account scope's, or its one frame.
 */
const framing = async (room: Rooms, record: Pushed): Promise<Framed> => {
  const pushed = record.room;
  if (pushed === undefined) return { frames: [], at: () => undefined, arrives: () => false };
  await room.moved(pushed.sealed ?? []);
  const frames = await room.admit(
    new Writer(new Uint8Array(record.writer)).hex,
    record.envelope.mutationId,
    pushed.frames ?? [],
  );
  const rooms = new Map<string, string>();
  for (const { table, rowId, room: named } of pushed.units ?? [])
    if (named !== undefined) rooms.set(`${table}\u0000${rowId}`, named);
  const arrived = new Set(
    (pushed.frames ?? []).flatMap(({ room: framed, arrivals }) =>
      (arrivals ?? []).map(({ table, rowId }) => `${framed}\u0000${table}\u0000${rowId}`),
    ),
  );
  const accounted = frames.find(({ room: framed }) => decodeNamed(framed).kind === "account");
  const framedAt = (table: string, rowId: string) => {
    const named = rooms.get(`${table}\u0000${rowId}`);
    return named === undefined
      ? (accounted ?? (frames.length === 1 ? frames[0] : undefined))
      : frames.find((each) => each.room === named);
  };
  const at = (table: string, rowId: string): ArrayBuffer | undefined => {
    const frame = framedAt(table, rowId);
    return frame === undefined ? undefined : Rooms.framed(frame);
  };
  const arrives = (table: string, rowId: string): boolean => {
    const frame = framedAt(table, rowId);
    return frame !== undefined && arrived.has(`${frame.room}\u0000${table}\u0000${rowId}`);
  };
  if (frames.length > 0)
    await room.supersede(
      frames,
      (pushed.units ?? []).flatMap(({ table, rowId, unit, cells }) =>
        unit === "" ? cells.map((cell) => ({ table, rowId, cell })) : [],
      ),
      pushed.plain === true && record.fields.length === 0,
    );
  return { frames, at, arrives };
};

/**
 * {@link Ranked}, {@link SupersededLaw}: an applied record's claims, and the marks and sources of
 * each unit of a room row its push renders: the plain fields it wrote, and each collaborative field
 * it renders here; a deferred field's marks are its fold's. A unit no frame of the record covers
 * takes the record's synthesized source.
 */
const roomed = async (room: Rooms, record: Pushed, { at, arrives }: Framed): Promise<void> => {
  const pushed = record.room;
  if (pushed === undefined) return;
  const writer = new Writer(new Uint8Array(record.writer)).hex;
  if (record.outcome === "rejected" || record.outcome === "limitExceeded") {
    await room.pass(writer, pushed.claims ?? []);
    return;
  }
  const rows = new Set((pushed.units ?? []).map(({ table, rowId }) => `${table}\u0000${rowId}`));
  const units = [
    ...(pushed.units ?? []).filter(({ cells }) => cells.length > 0),
    ...(record.rendering
      ? record.fields.flatMap(({ owner, refused }) =>
          refused === true || !rows.has(`${owner.table}\u0000${owner.rowId}`)
            ? []
            : [{ ...owner, unit: owner.name, cells: [owner.name] }],
        )
      : []),
  ];
  const counter = record.envelope.mutationId;
  if (pushed.read !== undefined) {
    const wrote = new Set(
      units.flatMap(({ table, rowId, cells }) =>
        cells.map((cell) => Rooms.cell({ table, rowId, cell })),
      ),
    );
    await room.claim({ writer, counter }, pushed.claims ?? [], wrote, new Set(pushed.read));
  }
  for (const unit of units) {
    const bytes = at(unit.table, unit.rowId);
    await room.render(
      unit,
      [
        {
          writer,
          counter,
          ...(bytes === undefined
            ? {}
            : { frame: Rooms.frame(bytes, arrives(unit.table, unit.rowId)) }),
        },
      ],
      unit.cells,
    );
  }
};

/** {@link Deferred}: a record the push defers writes at head nowhere and names no revision, and one
 * naming a collaborative row has no effect beyond that row's collaborative fields. */
const ensureDeferred = ({
  effects,
  fields,
  beyond,
}: Pick<Infer<ReturnType<typeof pushedValidator>>, "effects" | "fields" | "beyond">): void => {
  if ((effects?.revisions.length ?? 0) > 0 || fields.some(({ compile }) => compile !== undefined))
    throw hostedError("EMBEDDED_INVARIANT", "a deferred record writes at head or names a revision");
  const rows = new Set(fields.map(({ owner }) => `${owner.table}\u0000${owner.rowId}`));
  if (
    rows.size > 1 ||
    (rows.size === 1 &&
      (beyond !== undefined ||
        (effects !== undefined &&
          (effects.inserts !== "" || effects.schedules.length > 0 || effects.uploads.length > 0))))
  )
    throw hostedError("EMBEDDED_INVARIANT", "a deferred record's effect lies beyond one row");
};

const logged = async (
  ctx: MutationCtx,
  args: Infer<ReturnType<typeof pushedValidator>>,
  tails: Map<string, Tail>,
  {
    replicas,
    admissions,
    insertions,
    fences,
  }: { replicas: Replicas; admissions: Admissions; insertions: Insertions; fences: Fences },
  spent: Spent,
  room: (table: string, rowId: string) => ArrayBuffer | undefined = () => undefined,
): Promise<Infer<ReturnType<typeof loggedAnswerValidator>>> => {
  const from = admissions.from;
  const counter = args.envelope.mutationId;
  if (replicas.answer() !== undefined) throw Replicas.unadmitted(counter);
  const dot = counter + 1;
  if (!args.rendering) ensureDeferred(args);
  await insertions.insert(
    args.envelope.inserts,
    args.effects?.inserts ?? "",
    new Set(args.filed),
    counter,
    args.root,
  );
  const snapshot = ctx.meta.getSnapshotTs();
  const now = stamp(snapshot);
  const writing = new Author(ctx.db, snapshot);
  const writer = new Writer(new Uint8Array(args.writer));
  const committed: Committed[] = [];
  const rendered: {
    field: string;
    cuts: Cut[];
    log: string;
    passed: boolean;
    digest?: string;
  }[] = [];
  const tailed = (field: string): Tail => {
    const held = tails.get(field) ?? new Tail();
    tails.set(field, held);
    return held;
  };
  const stamped = async (
    field: string,
    cuts: Cut[],
    log: Id<"fieldLog">,
    passed: boolean,
    held: { value?: Value } | { digest: string; unmoved: boolean } | undefined,
  ): Promise<void> => {
    if (held === undefined) {
      rendered.push({ field, cuts, log, passed });
      return;
    }
    const { digest, unmoved } = "digest" in held ? held : await hosting(ctx.db, held.value, cuts);
    await ctx.db.patch("fieldLog", log, { digest });
    tailed(field).rendered(digest);
    if (passed && unmoved) await writing.unmoved(log);
    rendered.push({ field, cuts, log, passed, digest });
  };
  const admitted = (at: number): Row => {
    const bytes = args.rows[at];
    if (bytes === undefined)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a record's write names a row it does not carry",
      });
    return Author.admit(bytes, writer, dot, args.clock, args.minted, now);
  };
  const closed = async (at: number, field: string): Promise<Row> => {
    const row = admitted(at);
    const reading = spent.now();
    const prior = await logPrior(ctx.db, field, row, tailed(field).below(row), from);
    spent.add("prior", reading);
    return closedRow(row, prior);
  };
  const appending = spent.now();
  for (const { step, ...named } of args.adopted)
    await writing.apply({ ...named, started: false }, step);
  for (const start of args.starts ?? []) {
    const { field, owner, kind } = start;
    const begun = await writing.start({ field, owner, kind, started: false }, start);
    if (begun?.written?.row === undefined) continue;
    const row = Row.decode(new Uint8Array(begun.written.row));
    const log = await writing.hosted(field, owner, row, begun.written.digest);
    await stamped(field, begun.cuts, log, false, { value: undefined });
  }
  for (const row of Paged.decode(args.fence)) await writing.fence(row);
  await fences.bump(Paged.decode(args.bump));
  for (const { compile, at, refused, cap, upTo, rendered: cuts, held, ...named } of args.fields) {
    if (compile !== undefined) {
      const { cuts, log, passed } = await writing.head(
        named,
        compile,
        [writer, dot],
        args.seq,
        tailed(named.field),
        at === undefined ? undefined : await closed(at, named.field),
      );
      if (args.rendering) await stamped(named.field, cuts, log, passed, held);
    } else if (at === undefined)
      throw new ConvexError({
        code: "EMBEDDED_INVALID_ARGUMENT",
        message: "a record's write names neither a row nor a value",
      });
    else if (refused === true) {
      const capabilities = await admissions.capabilities();
      const disclosed = capabilities.refusal(args.identity, named.field, upTo, cap) === undefined;
      const row = await closed(at, named.field);
      await writing.refuse(named, row, args.seq, disclosed, tailed(named.field));
      committed.push({ field: named.field });
    } else {
      const row = await closed(at, named.field);
      const tail = tailed(named.field);
      if (!args.rendering)
        await writing.defer(named, row, args.seq, tail, room(named.owner.table, named.owner.rowId));
      else if (cuts === undefined)
        throw new ConvexError({
          code: "EMBEDDED_INVALID_ARGUMENT",
          message: "a rendering record's write names no rendered view",
        });
      else {
        const { log, passed } = await writing.render(named, row, args.seq, tail);
        await stamped(named.field, cuts, log, passed, held);
      }
    }
  }
  spent.add("append", appending);
  const settling = spent.now();
  const answered = await replicas.settle(args.outcome, args.effects, undefined, committed);
  spent.add("settle", settling);
  return {
    ...answered,
    stamp: now,
    rendered,
    tails: [...tails].map(([field, tail]) => ({ field, tail: tail.fresh() })),
    born: Paged.encode([...writing.born]),
    admission: replicas.admission,
  };
};

/**
 * {@link Admission}, {@link Asked}, {@link Replay}, {@link Held}: a push call's first component
 * call, before any record's handler runs: the state's epoch and stamp, the replica's admission row
 * and its bind, read once, the answers the call asked for again, and the admission row, which the
 * call holds. Every settle of the call after it ({@link push}, {@link refuse}) stands on what it
 * checked in the same transaction and is handed the row.
 */
export const admit = mutation({
  get args() {
    return {
      replicaId: v.string(),
      identity: v.optional(v.string()),
      root: v.string(),
      epoch: epochValidator(),
      records: v.array(v.object({ counter: v.number(), seed: v.string() })),
      caps: v.optional(v.literal(true)),
    };
  },
  get returns() {
    return v.object({
      bound: v.boolean(),
      answers: v.array(answerValidator()),
      admission: admissionValidator(),
      caps: v.optional(v.bytes()),
    });
  },
  handler: async (ctx, args) => await Replicas.admit(ctx, args),
});

/** {@link Sealed} */
export const seal = mutation({
  get args() {
    return {
      identity: v.optional(v.string()),
      root: v.string(),
      retired: v.array(v.string()),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, args) => {
    await Replicas.seal(ctx, args);
    return null;
  },
});

const claimedValidator = () => ({
  writer: v.bytes(),
  identity: v.optional(v.string()),
  root: v.string(),
  envelope: envelopeValidator(),
  clock: v.number(),
  minted: v.number(),
  from: v.optional(v.number()),
  rows: v.array(v.bytes()),
  keyed: v.optional(keyedValidator()),
  acked: v.number(),
  epoch: epochValidator(),
});

/** {@link Admitted}, {@link Collected}, {@link Room} */
export const refuse = mutation({
  get args() {
    return {
      ...claimedValidator(),
      error: errorValidator(),
      gone: v.array(droppedValidator()),
      held: v.optional(judgedValidator()),
      admission: v.optional(admissionValidator()),
      /** {@link SupersededLaw}: the claims the refused record carried, which pass on. */
      claims: v.optional(v.array(roomClaimValidator())),
    };
  },
  get returns() {
    return admittedValidator();
  },
  handler: async (ctx, { gone, held, admission, claims, ...args }) => {
    await new Collect(ctx).start(new Pass(ctx), gone);
    const admissions = new Admissions(ctx, admission);
    const replicas = await admissions.next(args);
    const answered = replicas.answer();
    if (answered !== undefined)
      return { ...answered, admitted: false, admission: admissions.admission };
    const outcome = Outcome.ran(Outcome.thrown(args.error));
    const settled = await replicas.settle(outcome, undefined, args.error, [], held);
    const rooms = new Rooms(ctx);
    const writer = new Writer(new Uint8Array(args.writer)).hex;
    await rooms.release(writer, args.envelope.mutationId);
    await rooms.pass(writer, claims ?? []);
    await admissions.close();
    return { ...settled, admitted: true, admission: admissions.admission };
  },
});

/** {@link Resend}: a push call's records its replica's admission row already answered, each
 * answered from its receipt in one call, so a receipt document is read once however many of its
 * records went again. */
export const resent = mutation({
  get args() {
    return {
      records: v.array(v.object(claimedValidator())),
      admission: admissionValidator(),
      caps: v.optional(v.literal(true)),
    };
  },
  get returns() {
    return v.object({
      answers: v.array(answerValidator()),
      caps: v.optional(v.bytes()),
    });
  },
  handler: async (ctx, { records, admission, caps }) => {
    const admissions = new Admissions(ctx, admission);
    const answers: Infer<ReturnType<typeof answerValidator>>[] = [];
    for (const record of records) {
      const answered = (await admissions.next(record)).answer();
      if (answered === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a resent record its admission row admits to run");
      answers.push(answered);
    }
    const key =
      caps === true && answers.some((answer) => (answer.effects?.inserts ?? "").length > 0)
        ? (await Secret.open(ctx.db)).caps.slice().buffer
        : undefined;
    return { answers, ...(key === undefined ? {} : { caps: key }) };
  },
});

/** {@link Admitted}, {@link Fence}, {@link Delta}, {@link Runs}, {@link Invited} */
export const push = mutation({
  get args() {
    return {
      records: v.array(pushedValidator()),
      tails: tailsValidator(),
      admission: v.optional(admissionValidator()),
      heads: v.optional(headsValidator()),
      caps: v.optional(v.literal(true)),
    };
  },
  get returns() {
    return v.object({
      records: v.array(loggedAnswerValidator()),
      spent: v.record(v.string(), v.number()),
      heads: v.optional(headsAnswerValidator()),
      caps: v.optional(v.bytes()),
    });
  },
  handler: async (ctx, { records, tails: handed, admission, heads, caps }) => {
    const out: Infer<ReturnType<typeof loggedAnswerValidator>>[] = [];
    const spent = new Spent();
    const snapshot = ctx.meta.getSnapshotTs();
    const tails = await Author.handed(ctx.db, snapshot, handed);
    const admissions = new Admissions(ctx, admission);
    const insertions = new Insertions(ctx.db);
    const fences = new Fences(ctx);
    const room = new Rooms(ctx);
    for (const record of records) {
      const admitting = spent.now();
      const replicas = await admissions.next(record);
      spent.add("admission", admitting);
      const framed = await framing(room, record);
      out.push(
        await logged(
          ctx,
          record,
          tails,
          { replicas, admissions, insertions, fences },
          spent,
          framed.at,
        ),
      );
      await roomed(room, record, framed);
      for (const { principal, table, row } of record.admits ?? [])
        await new Keyrings(ctx).admit(ctx, principal, table, row);
    }
    await fences.close();
    const closing = spent.now();
    await admissions.close();
    spent.add("close", closing);
    const key =
      caps === true
        ? ((await admissions.capabilities()).key ?? (await Secret.open(ctx.db)).caps.slice().buffer)
        : undefined;
    if (heads === undefined)
      return { records: out, ...spent.wire, ...(key === undefined ? {} : { caps: key }) };
    const holding = spent.now();
    const held = await new Heads(ctx, heads).run();
    spent.add("heads", holding);
    return {
      records: out,
      ...spent.wire,
      heads: held,
      ...(key === undefined ? {} : { caps: key }),
    };
  },
});

/** {@link Born}, {@link Control}: a step the fold of a born field leaves, named on its row's
 * control. */
export const born = mutation({
  get args() {
    return { fields: v.array(v.object({ field: v.string(), kind: v.any() })) };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { fields }) => {
    const snapshot = ctx.meta.getSnapshotTs();
    const controls = new Controls(ctx.db);
    for (const { field, kind } of fields) {
      const { slice, shown } = await logBorn(ctx.db, field);
      const tail = new Tail(new View(), new View(), [], shown, undefined, [], snapshot);
      await (await Field.open(ctx.db, field, kind, snapshot, tail)).fold(ctx.db, slice, false);
      const root = await ctx.db
        .query("fieldRoots")
        .withIndex("by_field", (q) => q.eq("field", field))
        .unique();
      const owner = root !== null && Field.stepping(root) ? await controls.field(field) : null;
      const control = owner === null ? null : await controls.row(owner.table, owner.rowId);
      if (owner !== null && control !== null)
        await ctx.db.patch("rowControls", control._id, {
          moved: [...(control.moved ?? []), { field, name: owner.name }],
        });
    }
    return null;
  },
});

const hostingValidator = () =>
  v.object({
    field: v.string(),
    owner: ownerValidator(),
    kind: v.any(),
    head: v.optional(v.any()),
    headDigest: v.optional(v.string()),
    written: v.optional(v.any()),
    digest: v.string(),
    held: v.optional(v.any()),
    heads: v.optional(v.array(positionsValidator())),
    ids: v.optional(v.array(positionsValidator())),
  });

const compiledValidator = () =>
  v.object({
    compiled: v.array(
      v.object({
        field: v.string(),
        adopted: v.optional(stepValidator()),
        written: v.optional(stepValidator()),
        cuts: v.array(cutValidator()),
        named: v.optional(v.array(namedValidator())),
        unstarted: v.optional(v.literal(true)),
      }),
    ),
    at: v.int64(),
  });

const compiling = async (
  db: QueryCtx["db"],
  snapshot: bigint,
  writes: readonly Infer<ReturnType<typeof hostingValidator>>[],
  entered: boolean,
): Promise<Infer<ReturnType<typeof compiledValidator>>> => {
  const compiled = [];
  for (const write of writes) {
    const step = await Author.compile(db, snapshot, write, new Tail(), entered);
    if (step !== undefined) compiled.push({ field: write.field, ...step });
  }
  return { compiled, at: snapshot };
};

/** {@link Hosted}, {@link Snapshot} */
export const compile = internalQuery({
  get args() {
    return { writes: v.array(hostingValidator()) };
  },
  get returns() {
    return compiledValidator();
  },
  handler: async (ctx, { writes }) =>
    await compiling(ctx.db, ctx.meta.getSnapshotTs(), writes, false),
});

const hostedValidator = () =>
  v.union(
    v.null(),
    v.literal("reminting"),
    v.object({
      logged: v.array(
        v.object({
          field: v.string(),
          log: v.string(),
          digest: v.string(),
          cuts: v.array(cutValidator()),
        }),
      ),
      named: v.array(namedValidator()),
      woken: v.array(v.string()),
    }),
  );

/** {@link Hosted}, {@link Calls}, {@link Snapshot}, {@link Woken} */
export const hosted = mutation({
  get args() {
    return {
      writes: v.array(hostingValidator()),
      bump: v.array(rowValidator()),
      handles: v.optional(handlesValidator()),
      /** {@link Ranked}: the plain cells of room rows the run wrote, which no room frame made:
       * each takes a synthesized source in the run's transaction. */
      rooms: v.optional(
        v.array(
          v.object({
            table: v.string(),
            rowId: v.string(),
            room: v.optional(v.string()),
            cells: v.array(v.string()),
          }),
        ),
      ),
    };
  },
  get returns() {
    return hostedValidator();
  },
  handler: async (
    ctx,
    { writes, bump, handles, rooms },
  ): Promise<Infer<ReturnType<typeof hostedValidator>>> => {
    const room = new Rooms(ctx);
    for (const { table, rowId, room: named, cells } of rooms ?? [])
      await room.render({ table, rowId, unit: "", room: named }, [{}], cells);
    if (!(await Stamp.stands(ctx, handles)))
      return (await Stamp.reminting(ctx.db)) === undefined ? null : "reminting";
    await Secret.open(ctx.db);
    const snapshot = ctx.meta.getSnapshotTs();
    const stale: Infer<ReturnType<typeof compiledValidator>> =
      writes.length === 0
        ? { compiled: [], at: snapshot }
        : await ctx.runQuery(internal.fields.compile, { writes }, { useStaleSnapshot: true });
    const { compiled } =
      stale.at < snapshot ? await compiling(ctx.db, snapshot, writes, true) : stale;
    const based = new Map(
      writes.map((write) => [write.field, write.held !== undefined ? write.held : write.head]),
    );
    const writing = new Author(ctx.db, snapshot);
    const fences = new Fences(ctx);
    await fences.bump(await fences.unfenced(bump));
    await fences.close();
    const logged: { field: string; log: string; digest: string; cuts: Cut[] }[] = [];
    const hosting = new Map(writes.map((write) => [write.field, write]));
    const woken = new Set<string>();
    const steps: (Compiled & { field: string })[] = [];
    for (const step of compiled) {
      const write = hosting.get(step.field);
      if (step.unstarted !== true) steps.push(step);
      else if (write !== undefined && (write.head !== undefined || write.written !== undefined)) {
        const started = await writing.start(
          { field: write.field, owner: write.owner, kind: write.kind, started: false },
          write,
        );
        woken.add(write.field);
        if (started !== undefined) steps.push({ field: write.field, ...started });
      }
    }
    const named = steps.flatMap((step) => step.named ?? []);
    const hostedOf = new Map(named.map(({ id, lineage }) => [lineage, id]));
    for (const { field, adopted, written, cuts } of steps) {
      const owner = (): Owner => {
        const named = hosting.get(field)?.owner;
        if (named === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a hosted row names no row");
        return named;
      };
      if (adopted?.row !== undefined)
        await writing.hosted(
          field,
          owner(),
          Row.decode(new Uint8Array(adopted.row)),
          adopted.digest,
        );
      else if (adopted !== undefined) await writing.shown(field, adopted.digest, snapshot);
      if (written?.row !== undefined) {
        const digest = hashValue(
          Domain.PLAIN,
          Lineage.hosting(applyCuts(based.get(field), cuts), hostedOf) ?? null,
        );
        const log = await writing.hosted(
          field,
          owner(),
          Row.decode(new Uint8Array(written.row)),
          digest,
        );
        logged.push({ field, log, digest, cuts });
      } else if (written !== undefined) await writing.shown(field, written.digest);
      if (adopted?.row !== undefined || written?.row !== undefined) woken.add(field);
    }
    return { logged, named, woken: [...woken] };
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
      const held = capabilities.check(identity, field, upTo, cap);
      const proof =
        handed === undefined ? undefined : await proving(ctx.db, field, named, handed, snapshot);
      const seed = await logSeed(ctx.db, field, proof?.digest ?? named);
      const later = seed !== undefined && seed > held ? seed : held;
      if (proof === undefined) {
        if (seed !== undefined)
          out.push({
            field,
            cap: capabilities.cap(identity, field, later),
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
      out.push({ field, cap: capabilities.cap(identity, field, bound), upTo: bound, seeded });
    }
    return out;
  },
});

/** {@link Adopted} */
export const digest = query({
  get args() {
    return { field: v.string() };
  },
  get returns() {
    return v.union(v.string(), v.null());
  },
  handler: async (ctx, { field }) => {
    const held = await Field.open(ctx.db, field, { kind: "value" }, ctx.meta.getSnapshotTs());
    return held.rendered === null ? null : (held.digest ?? NOTHING);
  },
});

/** {@link Adopted}, {@link Shown} */
export const rendered = mutation({
  get args() {
    return {
      writes: v.array(v.object({ log: v.string(), digest: v.string(), raises: v.boolean() })),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { writes }) => {
    const writing = new Author(ctx.db, ctx.meta.getSnapshotTs());
    for (const { log, digest, raises } of writes) {
      const id = ctx.db.normalizeId("fieldLog", log);
      if (id === null) continue;
      await ctx.db.patch("fieldLog", id, { digest });
      if (raises) await writing.unmoved(id);
    }
    return null;
  },
});

/** {@link Control}: the control of the row `field` belongs to, as its field reads it. */
export const control = query({
  get args() {
    return { field: v.string() };
  },
  get returns() {
    return v.union(
      v.null(),
      v.object({
        owner: ownerValidator(),
        term: v.number(),
        job: v.optional(v.string()),
        failure: v.optional(v.string()),
      }),
    );
  },
  handler: async (ctx, { field }) => {
    const controls = new Controls(ctx.db);
    const owner = await controls.field(field);
    const held = owner === null ? null : await controls.row(owner.table, owner.rowId);
    return owner === null || held === null
      ? null
      : {
          owner: { table: owner.table, rowId: owner.rowId, name: owner.name },
          term: held.term,
          ...(held.link.kind === "linked" ? { job: held.link.job } : {}),
          ...(held.link.kind === "wedged" ? { failure: held.link.message } : {}),
        };
  },
});

/** {@link Slice}: the logs a row's table declares a field of. */
const logsValidator = () => v.object({ logged: v.boolean(), held: v.boolean() });

/** A held field of the row as the settle read it, which its fold takes as the row's ({@link
 * Slice}): its value, the row's bytes beside it and its version entry. */
const holdValidator = () =>
  v.object({
    name: v.string(),
    kind: kindValidator(),
    value: v.optional(v.any()),
    rest: v.number(),
    entry: v.optional(versionValidator()),
  });
type Handed = Infer<ReturnType<typeof holdValidator>>;

/** A held field's fold as the row's fold answers it: the value and version the row takes where it
 * shows them. */
const heldValidator = () =>
  v.object({
    field: v.string(),
    name: v.string(),
    shown: v.boolean(),
    version: v.optional(versionValidator()),
    value: v.optional(v.any()),
  });
type Kept = Infer<ReturnType<typeof heldValidator>>;

/** {@link Exit}, {@link Idle}: the row's control and its oldest line past the control's cut, one
 * seek of each log whatever the row's fields, and whether a held field holds a line past it
 * ({@link Unmoved}); a row whose held fields logged lines before its first fold, which writes its
 * control, answers its oldest line at term 0. */
export const driving = query({
  get args() {
    return { table: v.string(), rowId: v.string(), logs: v.optional(logsValidator()) };
  },
  get returns() {
    return v.union(
      v.null(),
      v.object({
        control: v.optional(v.id("rowControls")),
        term: v.number(),
        job: v.optional(v.string()),
        bound: v.optional(v.int64()),
        failure: v.optional(v.string()),
        wedge: v.optional(v.string()),
        stepping: v.boolean(),
        next: v.optional(
          v.object({
            ts: v.int64(),
            wake: v.optional(v.string()),
            held: v.optional(v.literal(true)),
          }),
        ),
      }),
    );
  },
  handler: async (ctx, { table, rowId, logs }) => {
    const held = await new Controls(ctx.db).row(table, rowId);
    const first = await new Lines(ctx.db, logs).first(
      table,
      rowId,
      held === null ? ORIGIN : Controls.through(held),
    );
    const next =
      first === null
        ? undefined
        : {
            ts: first.key.ts,
            ...(first.wake === undefined ? {} : { wake: first.wake }),
            ...(first.held === undefined ? {} : { held: first.held }),
          };
    if (held === null) return next === undefined ? null : { term: 0, stepping: false, next };
    return {
      control: held._id,
      term: held.term,
      ...(held.link.kind === "linked" ? { job: held.link.job } : {}),
      ...(held.link.kind === "linked" && typeof held.link.bound === "bigint"
        ? { bound: held.link.bound }
        : {}),
      ...(held.link.kind === "wedged"
        ? { failure: held.link.message, wedge: held.link.digest }
        : {}),
      stepping:
        (held.moved?.length ?? 0) > 0 ||
        (held.link.kind === "linked" && held.link.narrowed !== undefined),
      ...(next === undefined ? {} : { next }),
    };
  },
});

const cleared = (
  { table, rowId }: Doc<"rowControls">,
  term: number,
  through: Key | undefined,
  moved: readonly { field: string; name: string }[],
) => ({
  table,
  rowId,
  term,
  link: { kind: "idle" as const },
  ...(through === undefined ? {} : { through }),
  ...(moved.length === 0 ? {} : { moved: [...moved] }),
});

const foldedValidator = () =>
  v.object({
    fields: v.array(
      v.object({
        field: v.string(),
        name: v.string(),
        cuts: v.array(cutValidator()),
        named: v.array(namedValidator()),
        adopted: v.optional(v.literal(true)),
        shows: v.optional(v.literal(true)),
      }),
    ),
    held: v.array(heldValidator()),
    rows: v.number(),
    more: v.boolean(),
    term: v.number(),
    control: v.optional(v.id("rowControls")),
  });
type Folded = Infer<ReturnType<typeof foldedValidator>>;

const declaredValidator = () =>
  v.object({
    name: v.string(),
    kind: v.any(),
    seen: v.string(),
    held: v.object({ value: v.optional(v.any()), heads: v.array(positionsValidator()) }),
  });
type Declared = Infer<ReturnType<typeof declaredValidator>>;

const foldArgs = () => ({
  table: v.string(),
  rowId: v.string(),
  /** The room the row is in, by its audience row's id ({@link Ranked}): each unit its fold renders
   * takes its marks and its cells' sources, a synthesized one for a record no frame of it made. */
  room: v.optional(v.string()),
  fields: v.array(declaredValidator()),
  /** The row's held fields, whose lines a push logs with no control. */
  holds: v.optional(v.array(holdValidator())),
  job: v.optional(v.string()),
  limit: v.optional(v.number()),
});

/** {@link Slice}, {@link Split}, {@link Control}, {@link Idle}, {@link Adopted}, {@link Rendered},
 * {@link Folded}: one fold of a row's moved fields through one cut, none once a reset's clearing
 * began. */
export const fold = mutation({
  get args() {
    return foldArgs();
  },
  get returns() {
    return foldedValidator();
  },
  handler: async (ctx, args): Promise<Folded> => {
    const controls = new Controls(ctx.db);
    const [reset, found] = await Promise.all([
      Reset.waiting(ctx.db),
      controls.row(args.table, args.rowId),
    ]);
    const control =
      found !== null || (args.holds?.length ?? 0) === 0
        ? found
        : await ctx.db.get(
            "rowControls",
            await ctx.db.insert("rowControls", {
              table: args.table,
              rowId: args.rowId,
              term: 0,
              link: { kind: "idle" },
            }),
          );
    if (!reset.folds || control === null)
      return {
        fields: [],
        held: [],
        rows: 0,
        more: false,
        term: 0,
        ...(control === null ? {} : { control: control._id }),
      };
    const answer = await settled(ctx, args, control);
    const waits = reset.waits?.field;
    const waiting = waits === undefined ? null : await controls.field(waits);
    if (
      (waiting?.table === args.table && waiting.rowId === args.rowId) ||
      answer.held.some(({ field }) => field === waits)
    )
      await Reset.wake(ctx, reset.waits);
    return answer;
  },
});

interface Opened {
  readonly ref: string;
  readonly name: string;
  readonly field: Field;
  readonly adopted: boolean;
}

/** {@link Adopted}: a field of the row opened at `snapshot`, a plain write the rendered value does
 * not name adopted first; none where the field holds no rendered value. */
const opening = async (
  ctx: MutationCtx,
  { table, rowId }: { table: string; rowId: string },
  ref: string,
  { name, kind, seen, held }: Declared,
  snapshot: bigint,
): Promise<Opened | undefined> => {
  const opened = await Field.settle(ctx.db, ref, kind, snapshot);
  if (opened.rendered === null) return undefined;
  if ((opened.digest ?? NOTHING) === seen) return { ref, name, field: opened, adopted: false };
  await Secret.open(ctx.db);
  const tail = new Tail();
  await new Author(ctx.db, snapshot).adopt(
    { field: ref, owner: { table, rowId, name }, kind, started: false },
    await lineaged(ctx.db, opened, held.value, Lineage.placed(held.value, held.heads), seen),
    seen,
    tail,
  );
  const adopted = await Field.open(ctx.db, ref, kind, snapshot, Tail.decode(tail.delta));
  return adopted.rendered === null ? undefined : { ref, name, field: adopted, adopted: true };
};

/** {@link Slice}: the fields of one row a fold opens, each once, by the name its control gives. */
class Opener {
  readonly #opened = new Map<string, Opened | undefined>();
  readonly #declared: ReadonlyMap<string, Declared>;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly controls: Controls,
    private readonly args: ObjectType<ReturnType<typeof foldArgs>>,
    private readonly snapshot: bigint,
  ) {
    this.#declared = new Map(args.fields.map((each) => [each.name, each]));
  }

  get opened(): Opened[] {
    return [...this.#opened.values()].flatMap((each) => (each === undefined ? [] : [each]));
  }

  async open(ref: string, named?: string): Promise<Opened | undefined> {
    if (this.#opened.has(ref)) return this.#opened.get(ref);
    const name = named ?? (await this.controls.field(ref))?.name;
    const declared = name === undefined ? undefined : this.#declared.get(name);
    if (declared === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `a log row of ${this.args.table} names no field`);
    const opened = await opening(this.ctx, this.args, ref, declared, this.snapshot);
    this.#opened.set(ref, opened);
    return opened;
  }
}

/** {@link Slice}: a fold's cut, a key of the row's log in one transaction: every hosted row of a
 * transaction stands at one place, below its records, and a record's rows at its own. */
const same = (a: Key, b: Key): boolean =>
  a.ts === b.ts && (a.seq === b.seq || (a.seq < 0 && b.seq < 0));

/** {@link Settled}: a held field's flip, or an engine invariant its fold broke, as a flip carrying
 * the lines the row's fold walked, which the narrowed slice halves; any other failure as it was. */
const tried = (error: unknown, rows: number): unknown => {
  const code =
    error instanceof EmbeddedInvariantError ? "EMBEDDED_INVARIANT" : Folder.flipped(error);
  return code === undefined ? error : new ConvexError({ code, embeddedFlip: true, rows });
};

/** {@link Slice}: a held field of the row folded through `cut` over `slice`, or, without one, over
 * the rows its own fold reads; under `refused` its record at the cut flipped with that code. The
 * `store` is the row's, shared by its held fields, so what it reads once a row (`narrowed`, which
 * `Meter.NARROWED` charges once a row) it reads once. */
const holding = async (
  store: ConvexStore,
  { table, rowId, room }: { table: string; rowId: string; room?: string | undefined },
  field: string,
  { name, kind, value, rest, entry }: Handed,
  cut: Key,
  slice?: { rows: readonly Doc<"chunkRows">[]; more: boolean },
  refused?: string,
  rooms?: Rooms,
): Promise<Kept> => {
  const folding = new Folder(
    store,
    rooms === undefined || room === undefined ? undefined : { order: rooms, room },
  );
  const folded = await folding.run(
    {
      field,
      table,
      rowId,
      name,
      kind: ensureKind(kind),
      ...(value === undefined ? {} : { value }),
      rest,
      ...(entry === undefined ? {} : { entry }),
      cut,
      ...(slice === undefined ? {} : { slice }),
    },
    undefined,
    Folder.flip(refused),
  );
  if (rooms !== undefined && room !== undefined)
    await rooms.folded({ table, rowId, name }, folding.taken, room);
  return folded.kind === "folded"
    ? {
        field,
        name,
        shown: folded.shown,
        ...(folded.entered ? { version: folded.version } : {}),
        ...(folded.shown ? { value: folded.value } : {}),
      }
    : { field, name, shown: false };
};

/** {@link Control}, {@link Slice}, {@link Cursor}: the fold of every moved field of the row through
 * one cut, read in one walk of the row's log past the last, so a record is folded in every field it
 * wrote or in none, and a field no row or step moved is never read; a held field folds over the
 * chunk rows the walk read, and the cut closes where the walk read every line of its transaction. */
const settled = async (
  ctx: MutationCtx,
  args: ObjectType<ReturnType<typeof foldArgs>>,
  control: Doc<"rowControls">,
): Promise<Folded> => {
  const { table, rowId, job } = args;
  const limit = args.limit ?? Number.POSITIVE_INFINITY;
  const snapshot = ctx.meta.getSnapshotTs();
  const upTo =
    job !== undefined &&
    control.link.kind === "linked" &&
    control.link.job === job &&
    typeof control.link.bound === "bigint"
      ? control.link.bound
      : snapshot;
  const holds = new Map((args.holds ?? []).map((each) => [each.name, each]));
  const logs: Logs = { logged: args.fields.length > 0, held: holds.size > 0 };
  const fields = new Opener(ctx, new Controls(ctx.db), args, snapshot);
  for (const { field, name } of control.moved ?? []) await fields.open(field, name);
  const lineage = new Lineage(ctx.db);
  const held = new Map<string, string>();
  const chunks = new Map<string, Map<Id<"chunkRows">, Doc<"chunkRows">>>();
  const counted = new Map<string, Set<Id<"chunkRows">>>();
  let through: Key | undefined;
  let rows = 0;
  const answer = async (
    folds: readonly { ref: string; cuts: Cut[]; shows?: boolean }[],
    more: boolean,
    term: number,
    kept: readonly Kept[] = [],
  ): Promise<Folded> => {
    const opened = fields.opened;
    return {
      held: [...kept],
      rows,
      fields: await Promise.all(
        opened.map(async ({ ref, name, adopted: took }) => {
          const folded = folds.find((each) => each.ref === ref);
          const cuts = folded?.cuts ?? [];
          return {
            field: ref,
            name,
            cuts,
            named: await lineage.pairs(Lineage.values(cuts)),
            ...(took ? { adopted: true as const } : {}),
            ...(folded?.shows === true ? { shows: true as const } : {}),
          };
        }),
      ),
      more: more || opened.some((each) => each.adopted),
      term,
      control: control._id,
    };
  };
  const stepping = async (): Promise<{ field: string; name: string }[]> => {
    const out = [];
    for (const { ref, name } of fields.opened) {
      const root = await ctx.db
        .query("fieldRoots")
        .withIndex("by_field", (q) => q.eq("field", ref))
        .unique();
      if (root !== null && Field.stepping(root)) out.push({ field: ref, name });
    }
    return out;
  };
  const hand = async (through: Key | undefined): Promise<number> => {
    const term = control.term + 1;
    await ctx.db.replace(
      "rowControls",
      control._id,
      cleared(control, term, through, await stepping()),
    );
    return term;
  };
  const past = Controls.through(control);
  const moving = fields.opened.filter(({ field }) => field.moving);
  if (moving.length > 0) {
    for (const { field } of moving) await field.file(ctx.db);
    return await answer([], true, await hand(control.through === undefined ? undefined : past));
  }
  const taken = new Map<string, Logged[]>();
  const references = new Map<string, Rendered[]>();
  let group: {
    key: Key;
    ref: string;
    logged?: Logged;
    rendered?: Rendered;
    chunk?: { name: string; row: Doc<"chunkRows"> };
  }[] = [];
  const counts = new Map<string, { rows: number; moves: boolean }>();
  let bytes = 0;
  let ops = 0;
  const walk: { end: { kind: "drained" } | { kind: "stopped"; next: Key } } = {
    end: { kind: "drained" },
  };
  const commit = (): void => {
    for (const { key, ref, logged, rendered, chunk } of group) {
      through = key;
      if (chunk !== undefined) {
        held.set(ref, chunk.name);
        const read = chunks.get(ref) ?? new Map<Id<"chunkRows">, Doc<"chunkRows">>();
        read.set(chunk.row._id, chunk.row);
        chunks.set(ref, read);
        rows += 1;
        continue;
      }
      if (logged === undefined) continue;
      taken.set(ref, [...(taken.get(ref) ?? []), logged]);
      if (rendered !== undefined) references.set(ref, [...(references.get(ref) ?? []), rendered]);
      rows += 1;
      ops += logged.row.ops.length;
    }
    group = [];
  };
  const stop = (key: Key): void => {
    walk.end = { kind: "stopped", next: group[0]?.key ?? key };
    group = [];
  };
  for await (const line of new Lines(ctx.db, logs).walk(table, rowId, past, upTo)) {
    const { key } = line;
    const first = group[0];
    if (first !== undefined && !same(first.key, key)) {
      commit();
      if (logFull(rows, bytes, ops, limit)) {
        stop(key);
        break;
      }
    }
    if (line.kind === "chunk") {
      const read = counted.get(line.field) ?? new Set<Id<"chunkRows">>();
      if (through !== undefined && !read.has(line.row._id) && read.size >= ROWS) {
        stop(key);
        break;
      }
      read.add(line.row._id);
      counted.set(line.field, read);
      group.push({ key, ref: line.field, chunk: { name: line.name, row: line.row } });
      continue;
    }
    const { doc } = line;
    const opened = await fields.open(doc.field);
    if (opened === undefined || pastOrder(key, opened.field.past) <= 0) {
      group.push({ key, ref: doc.field });
      continue;
    }
    if (opened.field.moving) {
      stop(key);
      break;
    }
    const logged = decodeLogged(doc);
    const unshown = !(await opened.field.knows(logged));
    const count = counts.get(doc.field) ?? { rows: 0, moves: false };
    if (count.rows > 0 && unshown && !count.moves) {
      stop(key);
      break;
    }
    counts.set(doc.field, { rows: count.rows + 1, moves: count.moves || unshown });
    bytes += doc.row.byteLength;
    group.push({
      key,
      ref: doc.field,
      logged,
      ...(doc.room === undefined && args.room === undefined
        ? {}
        : {
            rendered: {
              writer: doc.writer,
              counter: doc.counter - 1,
              ...(doc.room === undefined ? {} : { frame: Rooms.frame(doc.room, false) }),
            },
          }),
    });
  }
  const { end } = walk;
  if (end.kind === "drained") commit();
  const cut = through;
  if (cut === undefined) {
    const steps = fields.opened.filter(({ field }) => field.moving || field.burying);
    if (steps.length === 0) {
      const { link } = control;
      if (
        (control.moved?.length ?? 0) > 0 ||
        (link.kind === "linked" && link.narrowed !== undefined)
      )
        await ctx.db.patch("rowControls", control._id, {
          moved: undefined,
          ...(link.kind === "linked"
            ? { link: { kind: "linked", job: link.job, bound: link.bound } }
            : {}),
        });
      return await answer([], false, control.term);
    }
    for (const { field } of steps)
      if (field.moving) await field.file(ctx.db);
      else await field.bury(ctx.db);
    return await answer([], true, await hand(control.through === undefined ? undefined : past));
  }
  const folds = [];
  for (const { ref, field } of fields.opened) {
    const slice = taken.get(ref) ?? [];
    if (slice.length === 0) continue;
    const { cuts, shows } = await field.fold(ctx.db, slice, true);
    folds.push({ ref, cuts, shows });
  }
  const rooms = new Rooms(ctx);
  for (const { ref, name } of fields.opened)
    await rooms.render({ table, rowId, unit: name }, references.get(ref) ?? [], [name]);
  const more = end.kind === "stopped" || upTo < snapshot;
  const folded: Kept[] = [];
  const store = new ConvexStore(ctx);
  for (const [ref, name] of held) {
    const hold = holds.get(name);
    if (hold === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `a chunk row of ${table} names no held field`);
    const read = [...(chunks.get(ref)?.values() ?? [])].sort((a, b) =>
      pastOrder(logPast(a), logPast(b)),
    );
    folded.push(
      await holding(store, args, ref, hold, cut, { rows: read, more }, undefined, rooms).catch(
        (error: unknown) => {
          throw tried(error, rows);
        },
      ),
    );
  }
  const closed = end.kind === "drained" || end.next.ts !== cut.ts;
  const term = await hand(closed ? { ts: cut.ts, seq: CLOSED } : cut);
  return await answer(folds, true, term, folded);
};

/** {@link Control}, {@link Shown}, {@link Hold}: the link a fold handed, the slice it narrows to
 * where it narrows a failed fold, and each field's shown digest; the row's control by the id the
 * fold or the settle's read of it answered, read by its row only where none did. */
export const hand = mutation({
  get args() {
    return {
      table: v.string(),
      rowId: v.string(),
      term: v.number(),
      job: v.string(),
      digests: v.array(v.object({ field: v.string(), digest: v.string() })),
      narrowed: v.optional(v.number()),
      control: v.optional(v.id("rowControls")),
    };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { table, rowId, term, job, digests, narrowed, control }) => {
    const held =
      control === undefined
        ? await new Controls(ctx.db).row(table, rowId)
        : await ctx.db.get("rowControls", control);
    const link = {
      term,
      link: {
        kind: "linked" as const,
        job,
        bound: ctx.db.vars.commitTs,
        ...(narrowed === undefined ? {} : { narrowed }),
      },
    };
    if (held !== null) await ctx.db.patch("rowControls", held._id, link);
    else if (narrowed !== undefined) await ctx.db.insert("rowControls", { table, rowId, ...link });
    const writing = new Author(ctx.db, ctx.meta.getSnapshotTs());
    for (const { field, digest } of digests) await writing.shown(field, digest);
    return null;
  },
});

/** {@link Unshown}, {@link Answered}, {@link Split}: the row's oldest unfolded record flipped in
 * every field it wrote, the held fields handed folded at its key under `refused` in the same call
 * (fields/merge.yaml, Cut), each answered for the settle's patch of the row. */
export const flip = mutation({
  get args() {
    return {
      table: v.string(),
      rowId: v.string(),
      fields: v.array(v.object({ name: v.string(), kind: v.any() })),
      holds: v.optional(v.array(holdValidator())),
      logs: v.optional(logsValidator()),
      refused: v.optional(v.string()),
      term: v.number(),
    };
  },
  get returns() {
    return v.object({ flipped: v.boolean(), held: v.array(heldValidator()) });
  },
  handler: async (ctx, { table, rowId, fields, holds, logs, refused, term }) => {
    const none = { flipped: false, held: [] };
    if (!(await Reset.waiting(ctx.db)).folds) return none;
    const controls = new Controls(ctx.db);
    const control = await controls.row(table, rowId);
    if (control?.term !== term) return none;
    const kinds = new Map(fields.map(({ name, kind }) => [name, kind]));
    const snapshot = ctx.meta.getSnapshotTs();
    const next = [];
    const held = new Map<string, string>();
    let oldest: Key | undefined;
    let end: Key | undefined;
    for await (const line of new Lines(ctx.db, logs).walk(
      table,
      rowId,
      Controls.through(control),
      snapshot,
    )) {
      const { key } = line;
      if (oldest !== undefined && !same(oldest, key)) break;
      end = key;
      if (line.kind === "chunk") {
        oldest ??= key;
        held.set(line.field, line.name);
        continue;
      }
      const { doc } = line;
      const name = (await controls.field(doc.field))?.name;
      const kind = name === undefined ? undefined : kinds.get(name);
      if (kind === undefined)
        throw hostedError("EMBEDDED_INVARIANT", `a log row of ${table} names no field`);
      const opened = await Field.open(ctx.db, doc.field, kind, snapshot);
      if (opened.moving) return none;
      if (pastOrder(key, opened.past) <= 0) continue;
      oldest ??= key;
      next.push({ field: doc.field, opened, doc });
    }
    let flipped = false;
    for (const { field, opened, doc } of next) {
      if (doc.verdict === "refused" || opened.shown.knows(doc.writer, doc.counter)) continue;
      await logAbove(ctx.db, field, doc.writer, doc.counter);
      const { writer, counter, stamp, frontier } = Row.decode(new Uint8Array(doc.row));
      await ctx.db.patch("fieldLog", doc._id, {
        ...(await spelledRow(ctx.db, field, new Row(writer, counter, stamp, frontier, []))),
        verdict: "refused",
      });
      await new Receipts(ctx.db, writer.hex).refuse(counter - 1, field);
      flipped = true;
    }
    const handed = new Map((holds ?? []).map((each) => [each.name, each]));
    const folded: Kept[] = [];
    const store = new ConvexStore(ctx);
    for (const [field, name] of end === undefined ? [] : held) {
      const hold = handed.get(name);
      if (hold === undefined || end === undefined) continue;
      folded.push(
        await holding(store, { table, rowId }, field, hold, end, undefined, refused).catch(
          (error: unknown) => {
            throw tried(error, 1);
          },
        ),
      );
      flipped = true;
    }
    return { flipped, held: folded };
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
    const dropped = Rows.decode(rows);
    if (dropped === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "collect: rows are not a list of rows");
    await new Collect(ctx).start(new Pass(ctx), dropped);
    return null;
  },
});

/** {@link Wedged}: the row's; {@link Folded}: none once a reset's clearing began, the slice
 * waiting on a field of the row woken to pass its rows. */
export const wedge = mutation({
  get args() {
    return { table: v.string(), rowId: v.string(), message: v.string(), digest: v.string() };
  },
  get returns() {
    return v.null();
  },
  handler: async (ctx, { table, rowId, message, digest }) => {
    const reset = await Reset.waiting(ctx.db);
    if (!reset.folds) return null;
    const controls = new Controls(ctx.db);
    const held = await controls.row(table, rowId);
    const link = { kind: "wedged" as const, code: "EMBEDDED_INVARIANT", message, digest };
    if (held === null) await ctx.db.insert("rowControls", { table, rowId, term: 0, link });
    else
      await ctx.db.replace("rowControls", held._id, {
        ...cleared(
          held,
          held.term,
          held.through === undefined ? undefined : Controls.through(held),
          held.moved ?? [],
        ),
        link,
      });
    const waits = reset.waits?.field;
    const waiting = waits === undefined ? null : await controls.field(waits);
    if (waiting?.table === table && waiting.rowId === rowId) await Reset.wake(ctx, reset.waits);
    return null;
  },
});

/** {@link TailLaw}: the tails of the fields a page's run returned, bound by its snapshot or each field's `upTo`. */
export const tails = query({
  get args() {
    return {
      fields: v.array(
        v.object({
          field: v.string(),
          cursor: v.union(cursorValidator(), v.null()),
          own: v.optional(v.string()),
          upTo: v.optional(v.int64()),
        }),
      ),
      room: v.object({ bytes: v.number(), documents: v.number(), ranges: v.number() }),
    };
  },
  get returns() {
    return v.array(tailedValidator());
  },
  handler: async (ctx, { fields, room }) => {
    const snapshot = ctx.meta.getSnapshotTs();
    const lineage = new Lineage(ctx.db);
    let left = logWithin(room);
    let stopped = false;
    const out: Infer<ReturnType<typeof tailedValidator>>[] = [];
    for (const { field, cursor, own, upTo: bound } of fields) {
      const upTo = bound !== undefined && bound < snapshot ? bound : snapshot;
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
        ...(own === undefined ? {} : { shown: await showing.get(Writer.replica(own).hex) }),
      });
    }
    return out;
  },
});

/** {@link Carried} */
export const lineages = query({
  get args() {
    return { rows: v.array(v.object({ table: v.string(), id: v.string() })) };
  },
  get returns() {
    return v.array(v.string());
  },
  handler: async (ctx, { rows }) => await new Lineage(ctx.db).of(rows),
});

/** {@link Calls}; {@link Compared}: the render leaves the row unmoved where the values are equal. */
const hosting = async (
  db: QueryCtx["db"],
  value: Value | undefined,
  cuts: readonly Cut[],
): Promise<{ digest: string; unmoved: boolean }> => {
  const hosted = new Map(
    (await new Lineage(db).pairs(Lineage.values(cuts))).map(({ id, lineage }) => [lineage, id]),
  );
  const rendered = Lineage.hosting(applyCuts(value, cuts), hosted) ?? null;
  return {
    digest: hashValue(Domain.PLAIN, rendered),
    unmoved: equalValues(rendered, value ?? null),
  };
};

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
  const paired = new Map(named.map(({ table, id, lineage: of }) => [`${table}\u0000${id}`, of]));
  const current =
    value !== undefined && held !== null && digest === held.digest && Lineage.aligned(held.kind);
  const known = await lineage.unhosted(
    current ? value : undefined,
    current ? heads : [],
    rows.filter(({ table, id }) => !paired.has(`${table}\u0000${id}`)),
  );
  const lineages = rows.map(
    ({ table, id }) => paired.get(`${table}\u0000${id}`) ?? known.get(`${table}\u0000${id}`) ?? id,
  );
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
  const of = new Map(
    placed.map(({ table, id }, at) => [`${table}\u0000${id}`, lineages[at] ?? id]),
  );
  return Lineage.rewrite(value, placed, (table, id) => of.get(`${table}\u0000${id}`) ?? id);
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

export const named = query({
  get args() {
    const rows = v.array(v.object({ table: v.string(), lineage: v.string() }));
    return { rows, held: v.optional(rows) };
  },
  get returns() {
    return v.array(v.union(v.string(), v.null()));
  },
  handler: async (ctx, { rows, held }) => await new Lineage(ctx.db).hosted(rows, held),
});

/**
 * {@link SpentLaw}: the rows whose writer's record the deployment decided with no row of it logged,
 * by their indices; a record's rows and its replica's `readyThrough` move in one transaction. A
 * writer of another partition than `identity`'s answers nothing.
 */
export const unlogged = query({
  get args() {
    return {
      identity: v.optional(v.string()),
      rows: v.array(v.object({ field: v.string(), writer: v.string(), counter: v.number() })),
    };
  },
  get returns() {
    return v.array(v.number());
  },
  handler: async (ctx, { identity, rows }) => {
    const spent: number[] = [];
    for (const [at, { field, writer, counter }] of rows.entries()) {
      const replica = await Replicas.row(ctx.db, writer);
      if (replica === null || replica.identity !== identity) continue;
      const doc = await ctx.db
        .query("fieldLog")
        .withIndex("by_dot", (q) =>
          q.eq("field", field).eq("writer", writer).eq("counter", counter),
        )
        .first();
      if (doc === null && replica.readyThrough >= counter - 1) spent.push(at);
    }
    return spent;
  },
});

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
      const { hex } = Writer.replica(replica);
      let held = ours.get(hex);
      if (held === undefined) {
        const replica = await Replicas.row(ctx.db, hex);
        held = replica !== null && replica.identity === identity;
        ours.set(hex, held);
      }
      if (!held) continue;
      const doc = await ctx.db
        .query("fieldLog")
        .withIndex("by_dot", (q) => q.eq("field", field).eq("writer", hex).eq("counter", counter))
        .first();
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
