import { ConvexError, type Infer, v, type Value } from "convex/values";
import type { FunctionHandle } from "convex/server";
import { decodeValue } from "../runtime/context/values";

import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { LIMITS } from "../lib/limits";
import { record as recordOf } from "../lib/record";
import { DocumentSize } from "../lib/size";
import type { Usage } from "../lib/limit";
import { Writer } from "../sequence/writer";
import { decodeNamed } from "../sequence/room/scope";
import type { Kind } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { Embedded } from "../schema/embedded";
import { type Id, type MutationCtx, type QueryCtx } from "./server";
import { Keyrings } from "./keyring";
import { Secret } from "./sequenced/secret";
import { Pass } from "./pass";
import { Heads } from "./chunked/heads";
import type { Prepared } from "./chunked/push";
import { digest } from "./chunked/version";
import { Unpushed } from "./chunked/unpushed";
import { Controls } from "./sequenced/controls";
import { ensureKind } from "./chunked/kind";
import { ROWS } from "./chunked/fold";
import { Paged, pagedValidator } from "../server/paged";
import {
  admissionValidator,
  answerValidator,
  type Committed,
  type Refused,
} from "./sequenced/answers";
import { claimedEnvelope, claimedMints, claimedRows, keptRows } from "./sequenced/claim";
import { Collect, type Dropped } from "./sequenced/collect";
import { type Cut, applyCuts, cutValidator } from "./sequenced/cut";
import { Field } from "./sequenced/field";
import { Fences } from "./sequenced/fences";
import { Insertions } from "./sequenced/insertions";
import { Judged, LETTER } from "./sequenced/judged";
import { Handed } from "./sequenced/handed";
import { Lineage, type Named } from "./sequenced/lineage";
import { closedRow, logBorn, logPast, logPrior, ORIGIN as ROOT, pastOrder } from "./sequenced/log";
import { Outcome } from "./outcome";
import { Meter, type Read } from "./meter";
import { Spent } from "./spent";
import { Admissions, type Settled as SettledRow } from "./sequenced/admissions";
import { Replicas } from "./sequenced/replicas";
import { Room as Rooms } from "./room";
import { Stamp } from "./stamp";
import { Tail, tailValidator } from "./sequenced/tail";
import { View } from "./sequenced/view";
import { stamp, Author } from "./sequenced/author";
import { Uploads } from "./uploads";
import type { pushedValidator } from "./pushed";
import { Row } from "../sequence/fold/row";
import type { HandedRow, HeldAnswer, Root } from "../server/batch";
import {
  type CrossAnswer,
  type CrossingArgs,
  Envelopes,
  type Landed,
  type Patch,
  type Pushed as Sent,
  type Step,
  type Stepped,
  stepValidator,
  steppedValidator,
} from "../server/batch";
import { Crossed } from "../server/crossed";
import { Inserts } from "../server/inserts";
import { Overtaken } from "../server/overtaken";
import { Runs } from "../server/runs";
import { Transport } from "../server/transport";
import type {
  Born,
  Collected,
  Hold,
  Settled as SettledLaw,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type {
  Admitted,
  Budget,
  Held,
  Runs as RunsLaw,
} from "../../../../docs/spec/mutations/replay.yaml";
import type {
  Bound,
  Claim as ClaimLaw,
  Resend,
} from "../../../../docs/spec/mutations/admission.yaml";
import type { Lost } from "../../../../docs/spec/sync/push.yaml";
import type { Shared } from "../../../../docs/spec/fields/lineage.yaml";
import type {
  Departed,
  Ranked,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience, Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Sealed } from "../../../../docs/spec/sync/reclaim.yaml";
import type { Reasked } from "../../../../docs/spec/fields/feeds.yaml";
import type { Line, Room, Whole } from "../../../../docs/spec/runtime/limits/transactions.yaml";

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

/** {@link Ranked}, {@link Departed} */
interface Framed {
  readonly frames: Awaited<ReturnType<Rooms["admit"]>>;
  readonly at: (table: string, rowId: string) => ArrayBuffer | undefined;
  readonly arrives: (table: string, rowId: string) => boolean;
}

/** {@link Ranked}, {@link SupersededLaw}, {@link Audience} */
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

/** {@link Ranked}, {@link SupersededLaw} */
const roomed = async (room: Rooms, record: Pushed, { at, arrives }: Framed): Promise<void> => {
  const pushed = record.room;
  if (pushed === undefined) return;
  const writer = new Writer(new Uint8Array(record.writer)).hex;
  if (record.outcome === "rejected" || record.outcome === "limitExceeded") {
    await room.pass(writer, pushed.claims ?? []);
    return;
  }
  for (const { table, rowId, holds } of pushed.units ?? []) room.holds(table, rowId, holds ?? []);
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

/** {@link Hold} */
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
): Promise<
  Omit<Infer<ReturnType<typeof loggedAnswerValidator>>, "admission"> & {
    admission: SettledRow | null;
  }
> => {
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

type Ran = Stepped;
/** {@link RunsLaw} */
type Run =
  | { readonly kind: "ran"; readonly ran: Ran }
  | { readonly kind: "refused"; readonly error: Refused }
  | { readonly kind: "overtaken" };
type Answer = CrossAnswer["answers"][number];
/** {@link Admitted} {@link Resend} {@link Born} */
type Admitted =
  | { readonly kind: "unread" }
  | { readonly kind: "asked"; readonly admissions: Admissions }
  | { readonly kind: "viewed"; readonly admissions: Admissions };
type Owed = Stepped["owed"][number];
type Render = Patch["rendered"][number];
type Left = Step["left"][number];

/** {@link Hold} */
interface Unflushed {
  readonly pushed: Sent;
  readonly ran: Ran;
  readonly verdicts: readonly HeldAnswer[];
}

const key = ({ table, rowId }: { table: string; rowId: string }): string =>
  `${table}\u0000${rowId}`;

/** {@link Hold}, {@link Admitted}, {@link Held}, {@link RunsLaw}, {@link Line}, {@link Room}, {@link Sealed}, {@link Resend}, {@link Reasked} */
export class Cross {
  readonly #spent = new Spent();
  readonly #meter: Meter;
  readonly #writer: ArrayBuffer;
  /** {@link Ranked} */
  readonly #room: Rooms;
  /** {@link Shared} */
  readonly #insertions: Insertions;
  /** {@link Hold} */
  readonly #fences: Fences;
  readonly #answers: Answer[] = [];
  readonly #result = { bytes: DocumentSize.value({ answers: [], room: 0 }), largest: 0 };
  /** {@link Admitted}, {@link Resend} */
  #admitted: Admitted = { kind: "unread" };
  #reclaimed: number | undefined;
  #unbounded = false;
  #cut = false;
  #contexts = 0;
  #costliest = 0;
  #most: Partial<Usage> = {};
  #ran: Usage | undefined;
  /** {@link Snapshot} */
  readonly #written = new Map<string, { table: string; rowId: string }>();
  /** {@link Snapshot} */
  readonly #snapped: ReadonlyMap<string, HandedRow>;
  readonly #tails = new Map<string, Handed>();
  readonly #woken = new Map<string, string>();
  readonly #named = new Map<string, Named>();
  #numbers: { table: string; number: number }[] = [];
  /** {@link Rooted} */
  #roots: Root[] = [];
  #unmetered: Read = Meter.UNREAD;
  readonly #holds = new Set<string>();
  readonly #minted = new Map<string, string>();
  /** {@link Born} */
  readonly #inserted = new Set<string>();
  /** {@link Born} */
  readonly #born = new Map<string, Kind>();
  readonly #landed: Landed[] = [];
  readonly #bare = new Map<string, Landed>();
  readonly #pending: Unflushed[] = [];
  /** {@link Hold} */
  readonly #owed = new Map<string, Owed>();
  #rendered: Render[] = [];
  #heads: Heads | undefined;
  /** {@link Hold} */
  readonly #left = new Map<string, Left>();
  /** {@link Hold} */
  readonly #shown = new Map<string, string>();
  readonly #gone = new Map<string, { table: string; rowId: string }>();
  /** {@link Collected} */
  readonly #dropped = new Map<string, Dropped>();
  readonly #bornRows = new Map<string, { table: string; rowId: string }>();
  readonly #spelled = new Map<string, string>();
  readonly #removed = new Set<string>();

  constructor(
    private readonly ctx: MutationCtx,
    private readonly args: CrossingArgs,
  ) {
    this.#writer = Writer.replica(args.replicaId).bytes.slice().buffer;
    this.#snapped = new Map(Paged.decode(args.rows).map((row) => [key(row), row]));
    this.#meter = new Meter(ctx);
    this.#room = new Rooms(ctx);
    for (const { table, rowId, row } of this.#snapped.values())
      this.#room.holds(table, rowId, Embedded.decode(row).units);
    this.#insertions = new Insertions(ctx.db);
    this.#fences = new Fences(ctx);
  }

  async run(): Promise<CrossAnswer> {
    const { args } = this;
    const partition = args.identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    if (
      (args.partition === undefined ? args.acked < 0 : args.partition !== partition) ||
      !(await this.#admit())
    )
      return await this.#unbind();
    for (const { pushed } of args.records)
      if (this.#through === undefined || pushed.counter > this.#through)
        for (const { table, localId } of Inserts.decode(pushed.inserts))
          this.#inserted.add(key({ table, rowId: localId }));
    const { held } = args;
    if (held !== undefined)
      this.#heads = new Heads(
        this.ctx,
        {
          ...held,
          ...(args.identity === undefined ? {} : { identity: args.identity }),
        },
        Paged.decode(args.places),
        args.records.map(({ pushed }) => pushed.held ?? []),
        this.#inserted,
        this.#room,
      );
    if (
      this.#admitted.kind === "unread" &&
      (args.records.length > 0 || args.partition === undefined)
    ) {
      let viewed;
      try {
        viewed =
          args.records.length === 0
            ? await Replicas.named(this.ctx.db, args.replicaId)
            : this.#heads === undefined
              ? await Admissions.view(this.ctx, new Writer(new Uint8Array(this.#writer)).hex)
              : await this.#heads.view();
      } catch (error) {
        if (Unpushed.decode(error)?.kind !== "unsnapshot") throw error;
        this.#end();
        return await this.#finish();
      }
      if (
        args.partition === undefined &&
        !(await Replicas.binds(this.ctx.db, viewed, args.replicaRoot, args.identity))
      )
        return await this.#unbind();
      if (args.records.length > 0)
        this.#admitted = {
          kind: "viewed",
          admissions: new Admissions(this.ctx, undefined, viewed),
        };
    }
    if ((args.retired ?? []).length > 0)
      await Replicas.seal(this.ctx, {
        ...(args.identity === undefined ? {} : { identity: args.identity }),
        root: args.replicaRoot,
        retired: args.retired ?? [],
      });
    await this.#rooting(args.audiences);
    for (let at = 0; !this.#cut && at < args.records.length; at += 1) {
      const step = await this.#record(at);
      if (step === "end") break;
      at += step;
    }
    return await this.#finish();
  }

  /** {@link Admitted}, {@link Bound} */
  async #admit(): Promise<boolean> {
    const { args } = this;
    if ((args.asked ?? []).length === 0) return true;
    const admitting = this.#spent.now();
    const { bound, answers, admission } = await Replicas.admit(this.ctx, {
      replicaId: args.replicaId,
      ...(args.identity === undefined ? {} : { identity: args.identity }),
      root: args.replicaRoot,
      epoch: args.epoch,
      records: args.asked ?? [],
    });
    this.#spent.add("admit", admitting);
    if (!bound) return false;
    this.#admitted = { kind: "asked", admissions: new Admissions(this.ctx, admission) };
    for (const told of answers) {
      if (this.#answers.length > 0 && this.#over) {
        this.#cut = true;
        break;
      }
      this.#answer({ ...told, rows: [] });
      if (Outcome.cuts(told.outcome, { kind: "asked" }))
        this.#reclaimed = Math.max(this.#reclaimed ?? told.readyThrough, told.readyThrough);
    }
    return true;
  }

  /** {@link Bound} */
  async #unbind(): Promise<CrossAnswer> {
    for (const _ of [...(this.args.asked ?? []), ...this.args.records])
      this.#answer(Cross.#unbound());
    return { ...(await this.#finish()), unbound: true };
  }

  /** {@link Admitted} */
  get #admissions(): Admissions {
    if (this.#admitted.kind === "unread")
      throw hostedError("EMBEDDED_INVARIANT", "a record its call read no admission row for");
    return this.#admitted.admissions;
  }

  /** {@link Admitted} */
  get #through(): number | undefined {
    return this.#admitted.kind === "unread"
      ? undefined
      : this.#admitted.admissions.admission?.readyThrough;
  }

  /** {@link Whole} */
  get #over(): boolean {
    return this.#result.bytes + this.#result.largest > LIMITS.functionResultBytes;
  }

  /** {@link Budget} */
  async #record(at: number): Promise<number | "end"> {
    const entry = this.args.records[at];
    if (entry === undefined) return "end";
    const { pushed } = entry;
    if (this.#unbounded) {
      this.#answer(Cross.#unbound());
      return 0;
    }
    if (this.#reclaimed !== undefined) {
      this.#answer({
        outcome: Outcome.told({ kind: "after" }),
        readyThrough: this.#reclaimed,
        rows: [],
      });
      return 0;
    }
    const metrics = await this.#meter.metrics();
    const used = Meter.usage(metrics);
    if (this.#ran !== undefined) this.#most = Meter.most(this.#most, this.#ran, used);
    this.#ran = used;
    const births = Math.ceil((this.#born.size + pushed.fields.length) / LIMITS.arrayItems);
    const room = LIMITS.pushContexts - this.#contexts - LIMITS.settleContexts - births;
    if (at > 0 && (this.#over || room < 1 || room < this.#costliest)) return this.#end();
    if (this.#through !== undefined && pushed.counter <= this.#through)
      return await this.#resent(at);
    if (entry.unrun !== undefined) {
      await this.#refuse(pushed, entry.unrun.error, entry.unrun.gone);
      return 0;
    }
    if (
      at > 0 &&
      Meter.short(metrics, Meter.plus(Meter.plus(Meter.LINE, Meter.SETTLE), this.#most)) !==
        undefined
    )
      return this.#end();
    let prepared: readonly Prepared[] = [];
    const heads = this.#heads;
    if (heads !== undefined && (pushed.held ?? []).length > 0) {
      const preparing = this.#spent.now();
      let preparation;
      try {
        preparation = await heads.prepare(pushed, this.#hosted);
      } catch (error) {
        const unpush = Unpushed.decode(error);
        if (unpush?.kind === "held")
          return this.#answers.length === 0 && at === 0 ? await this.#wait(pushed) : this.#end();
        if (unpush?.kind === "unsnapshot") return this.#end();
        throw error;
      }
      this.#spent.add("prepare", preparing);
      if (preparation.kind === "refused") {
        const { error, held } = heads.reject(pushed);
        await this.#refuse(pushed, error, [], held);
        return 0;
      }
      prepared = preparation.held;
    }
    const stepped = await this.#step(at, pushed, prepared);
    if (stepped.kind !== "ran") {
      if (heads !== undefined && (pushed.held ?? []).length > 0) await heads.unrun(pushed);
      if (stepped.kind === "overtaken") return this.#end();
      await this.#refuse(pushed, stepped.error, []);
      return 0;
    }
    const { ran } = stepped;
    this.#learn(ran, pushed);
    if (heads !== undefined && ran.held !== undefined)
      heads.left(ran.held.left, (id) => this.#minted.get(id));
    const verdicts =
      heads === undefined || ran.held === undefined || (pushed.held ?? []).length === 0
        ? []
        : await heads.judge(pushed, prepared, ran.held.held, ran.held.wrote, this.#hosted);
    if (heads !== undefined && ran.held?.hosted !== undefined)
      await heads.hosted(ran.held.hosted, pushed.counter, (id) => this.#minted.get(id));
    if (heads !== undefined && ran.held !== undefined)
      for (const { field, table, rowId, name, left } of ran.held.held) {
        const row = key({ table, rowId });
        const seat = `${row}\u0000${name}`;
        if (left.kind === "removed" || this.#bornRows.has(row)) continue;
        const value = await heads.shown(field, this.#hosted);
        const shown = digest(value);
        const holds =
          left.kind === "wrote"
            ? left.digest
            : (this.#shown.get(seat) ?? digest(recordOf(this.#snapped.get(row)?.row)?.[name]));
        this.#shown.set(seat, shown);
        if (holds === shown && !this.#last(at)) this.#written.set(row, { table, rowId });
        else this.#patched({ table, rowId, field: name, value });
      }
    this.#pending.push({ pushed, ran, verdicts });
    if (ran.push.rendering) await this.#flush(false);
    return 0;
  }

  /** {@link Room} */
  #end(): "end" {
    this.#cut = true;
    return "end";
  }

  /** {@link Respelled} */
  readonly #hosted = (id: string): string | undefined => this.#spelled.get(id);

  /** {@link Hold} */
  async #step(at: number, pushed: Sent, prepared: readonly Prepared[]): Promise<Run> {
    const { args, ctx } = this;
    const module = new Transport(pushed.functionName).module;
    const handle = args.steps.find((step) => step.module === module)?.handle;
    if (handle === undefined)
      throw hostedError("EMBEDDED_INVARIANT", `a push names ${pushed.functionName} unstepped`);
    const { args: authored, ...rest } = pushed;
    const named = new Set(
      [...pushed.fields, ...(pushed.held ?? [])].map(({ table, rowId }) => key({ table, rowId })),
    );
    const hosted = new Map([...this.#minted].map(([id, lineage]) => [lineage, id] as const));
    const naming = new Set(
      [...pushed.fields, ...(pushed.held ?? [])].map(({ table, rowId }) =>
        key({ table, rowId: hosted.get(rowId) ?? rowId }),
      ),
    );
    const refs = new Set([
      ...pushed.fields.map(({ table, rowId, field }) => Lineage.ref(table, rowId, field)),
      ...(pushed.held ?? []).map(({ field }) => field),
    ]);
    const request: Step = {
      replicaId: args.replicaId,
      replicaRoot: args.replicaRoot,
      ...(args.identity === undefined ? {} : { identity: args.identity }),
      contractId: args.contractId,
      epoch: args.epoch,
      acked: args.acked,
      ...(args.from === undefined ? {} : { from: args.from }),
      ...(args.carried === true ? { carried: true as const } : {}),
      seq: pushed.counter + 1,
      pushed: rest,
      functionName: pushed.functionName,
      args: authored,
      rows: [...named].flatMap((at) => {
        const row = this.#snapped.get(at);
        return row === undefined || this.#written.has(at) ? [] : [row];
      }),
      written: [...this.#written].flatMap(([at, row]) => (named.has(at) ? [row] : [])),
      holds: [...this.#holds],
      tails: [...this.#tails].flatMap(([field, tail]) =>
        refs.has(field) ? [{ field, tail: tail.wire }] : [],
      ),
      woken: [...this.#woken].map(([field, job]) => ({ field, job })),
      named: [...this.#named.values()],
      numbers: this.#numbers,
      roots: this.#roots,
      unmetered: this.#unmetered,
      ...(args.held === undefined
        ? {}
        : { held: { writer: args.held.writer, forget: [], whole: args.held.whole } }),
      born: [...this.#bornRows.values()],
      argued: prepared.flatMap(({ argument, expected }) =>
        argument === undefined ? [] : [{ argument, value: expected ?? null }],
      ),
      minted: [...this.#minted].map(([id, lineage]) => ({ id, lineage })),
      left: [...this.#left.values()].filter((leaving) => naming.has(key(leaving))),
      expected: (pushed.held ?? []).flatMap(({ field }, index) => {
        const head = prepared[index];
        return head === undefined
          ? []
          : [
              {
                field,
                digest: head.digest,
                ...(head.unminted === undefined ? {} : { unminted: head.unminted }),
                ...(head.spelled === undefined ? {} : { spelled: head.spelled }),
              },
            ];
      }),
      files: await this.#files(pushed),
      patch: this.#patch(),
      ...(this.#last(at) ? { last: true as const } : {}),
    };
    const stepping = this.#spent.now();
    let answered: unknown;
    try {
      answered = await ctx.runMutation(
        Cross.#handle(handle),
        { [Transport.FIELD]: Crossed.encode(stepValidator(), request) },
        { transactionLimits: await this.#meter.residual(Meter.plus(Meter.LINE, Meter.SETTLE)) },
      );
    } catch (error) {
      this.#rendered.unshift(...request.patch.rendered);
      return await this.#failed(error, at);
    }
    this.#spent.add("step", stepping);
    const ran = Crossed.decode(steppedValidator(), answered);
    this.#contexts += 1 + ran.contexts;
    this.#costliest = Math.max(this.#costliest, 1 + ran.contexts);
    return { kind: "ran", ran };
  }

  /** {@link Rooted} */
  async #rooting(rows: readonly { table: string; row: string }[]): Promise<void> {
    const keyrings = new Keyrings(this.ctx);
    const roots: Root[] = [];
    for (const { table, row } of rows)
      roots.push({ table, row, rooted: await keyrings.rooted(table, row) });
    this.#roots = roots;
  }

  /** {@link Hold}, {@link RunsLaw} */
  async #failed(error: unknown, at: number): Promise<Run> {
    if (Cross.#passes(error)) throw error;
    if (Overtaken.decode(error) !== undefined) {
      if (at === 0) throw hostedError("EMBEDDED_INVARIANT", "a call's first record overtaken");
      return { kind: "overtaken" };
    }
    const limit = await Runs.limit(this.#meter, error);
    if (limit !== undefined && at > 0) return { kind: "overtaken" };
    return { kind: "refused", error: await Runs.refusal(this.ctx, error, limit) };
  }

  static #passes(this: void, error: unknown): boolean {
    const data = error instanceof ConvexError ? recordOf(error.data) : undefined;
    return data?.[Transport.REKEY] === true || Unpushed.decode(error) !== undefined;
  }

  /** {@link SeatedLaw} */
  #last(at: number): boolean {
    return at + 1 === this.args.records.length;
  }

  /** {@link Hold} */
  #patch(): Patch {
    const rendered = this.#rendered;
    this.#rendered = [];
    return { rendered };
  }

  async #files(pushed: Sent): Promise<Step["files"]> {
    if (pushed.files.length === 0) return [];
    await new Stamp(this.ctx.db).ensure();
    return await Uploads.carried(
      this.ctx.db,
      {
        ...(this.args.identity === undefined ? {} : { identity: this.args.identity }),
        replicaId: this.args.replicaId,
      },
      pushed.files.map(({ storageId }) => storageId),
    );
  }

  #learn(ran: Ran, pushed: Sent): void {
    this.#unmetered = Meter.more(this.#unmetered, ran.unmetered);
    for (const pair of ran.named) this.#named.set(`${pair.table}\u0000${pair.id}`, pair);
    this.#numbers = ran.numbers;
    this.#roots = ran.roots;
    for (const row of ran.written) this.#written.set(key(row), row);
    for (const { table, id, localId } of new Inserts(pushed.inserts).taken(
      ran.push.effects?.inserts ?? "",
    )) {
      this.#written.set(key({ table, rowId: id }), { table, rowId: id });
      this.#minted.set(id, localId);
      this.#named.set(`${table}\u0000${id}`, { table, id, lineage: localId });
      if (this.#inserted.has(key({ table, rowId: localId })))
        this.#inserted.add(key({ table, rowId: id }));
    }
    for (const { field, job } of ran.woken) this.#woken.set(field, job);
    for (const row of ran.dropped) this.#dropped.set(key(row), row);
    for (const { field } of pushed.held ?? []) this.#holds.add(field);
    for (const owed of ran.owed) {
      const row = { table: owed.table, rowId: owed.id };
      this.#owed.set(key(row), owed);
      this.#written.set(key(row), row);
    }
    const { held } = ran;
    if (held === undefined) return;
    for (const leaving of held.left)
      this.#left.set(`${key(leaving)}\u0000${leaving.name}`, leaving);
    for (const row of held.gone) this.#gone.set(key(row), row);
    for (const row of held.born) this.#bornRows.set(key(row), row);
    for (const { id, lineage } of held.spelled) this.#spelled.set(lineage, id);
    for (const { table, rowId, name, left } of held.held) {
      const at = `${key({ table, rowId })}\u0000${name}`;
      if (left.kind === "removed") this.#removed.add(at);
      else this.#removed.delete(at);
    }
  }

  /** {@link SettledLaw}, {@link Hold} */
  async #flush(last: boolean): Promise<Awaited<ReturnType<Heads["log"]>> | undefined> {
    const { ctx } = this;
    const pending = this.#pending.splice(0);
    const filing = last && this.#admitted.kind !== "unread";
    const heads = filing ? this.#heads : undefined;
    if (pending.length === 0 && heads === undefined && !filing) return undefined;
    const logging = this.#spent.now();
    const handed = new Map<string, Handed>();
    for (const { ran } of pending)
      for (const { field, tail } of ran.push.tails)
        handed.set(field, (handed.get(field) ?? new Handed()).merge(tail));
    const snapshot = ctx.meta.getSnapshotTs();
    const tails = await Author.handed(
      ctx.db,
      snapshot,
      [...handed].map(([field, tail]) => ({ field, tail: tail.wire })),
    );
    const admissions = this.#admissions;
    const insertions = this.#insertions;
    const fences = this.#fences;
    const answers: { pending: Unflushed; logged: Awaited<ReturnType<typeof logged>> }[] = [];
    for (const each of pending) {
      const { tails: _tails, ...record } = each.ran.push;
      const replicas = await admissions.next(record);
      const framed = await framing(this.#room, record);
      answers.push({
        pending: each,
        logged: await logged(
          ctx,
          record,
          tails,
          { replicas, admissions, insertions, fences },
          this.#spent,
          framed.at,
        ),
      });
      await roomed(this.#room, record, framed);
      // docs/spec/sync/keys.yaml, Borne
      for (const root of record.roots ?? []) await new Keyrings(ctx).append(ctx, root, true);
      if ((record.roots ?? []).length > 0) await this.#rooting(this.#roots);
      for (const { principal, table, row } of record.admits ?? [])
        await new Keyrings(ctx).admit(ctx, principal, table, row);
    }
    const folded = heads === undefined ? undefined : await heads.log(admissions);
    if (last) {
      await admissions.file();
      await admissions.close();
    }
    this.#spent.add("log", logging);
    for (const { pending: each, logged: answered } of answers) await this.#settled(each, answered);
    if (folded !== undefined)
      for (const landed of Paged.decode(folded.landed)) this.#landed.push(landed);
    return folded;
  }

  async #settled(
    { pushed, ran, verdicts }: Unflushed,
    {
      rendered,
      tails,
      born,
      admission: _admission,
      ...answered
    }: Awaited<ReturnType<typeof logged>>,
  ): Promise<void> {
    const births = new Set(Paged.decode(born));
    for (const { field, kind } of ran.kinds)
      if (births.has(field)) this.#born.set(field, ensureKind(kind));
    const digests = new Map(ran.digests.map(({ field, digest }) => [field, digest]));
    const viewed = new Map(ran.fresh.map(({ field, tail }) => [field, new Handed(tail)]));
    for (const { field, tail } of tails)
      viewed.set(field, (viewed.get(field) ?? new Handed()).merge(tail));
    for (const [field, tail] of viewed) {
      const digest = digests.get(field);
      const wire = digest === undefined ? tail.wire : { ...tail.wire, digest };
      this.#tails.set(field, (this.#tails.get(field) ?? new Handed()).merge(wire));
    }
    if (ran.push.rendering) await this.#render(ran, rendered, digests);
    this.#answer({
      ...answered,
      rows: ran.rows,
      ...(ran.same === undefined ? {} : { same: ran.same }),
      ...(verdicts.length === 0 ? {} : { held: Judged.encode(verdicts) }),
      counter: pushed.counter,
    });
  }

  /** {@link Hold}, {@link Rendered} */
  async #render(
    ran: Ran,
    rendered: Awaited<ReturnType<typeof logged>>["rendered"],
    digests: ReadonlyMap<string, string>,
  ): Promise<void> {
    const writes = new Map(ran.push.fields.map((write) => [write.field, write]));
    const starts = new Map((ran.push.starts ?? []).map((start) => [start.field, start]));
    for (const { field, cuts } of rendered) {
      if (digests.has(field)) continue;
      const write = writes.get(field);
      const start = starts.get(field);
      const owner = write?.owner ?? start?.owner;
      if (owner === undefined) continue;
      const held = write?.held;
      if (
        write !== undefined &&
        (held === undefined || (!("value" in held) && !(start !== undefined)))
      )
        if (held === undefined || "digest" in held) continue;
      const base: Value | undefined =
        held !== undefined && "value" in held ? decodeValue(held.value) : undefined;
      this.#patched({
        table: owner.table,
        rowId: owner.rowId,
        field: owner.name,
        ...(await Cross.#rendering(this.ctx.db, base, cuts)),
      });
    }
  }

  /** {@link Hold}, {@link Snapshot} */
  #patched(render: Render): void {
    this.#written.set(key(render), { table: render.table, rowId: render.rowId });
    this.#rendered.push(render);
  }

  /** {@link Rendered} */
  static async #rendering(
    this: void,
    db: QueryCtx["db"],
    value: Value | undefined,
    cuts: readonly Cut[],
  ): Promise<{ value?: Value }> {
    const hosted = new Map(
      (await new Lineage(db).pairs([...Lineage.values(cuts), value])).map(({ id, lineage }) => [
        lineage,
        id,
      ]),
    );
    const rendered = Lineage.hosting(applyCuts(value, cuts), hosted);
    return rendered === undefined ? {} : { value: rendered };
  }

  #answer(held: Answer): void {
    const bytes = DocumentSize.value(held);
    this.#result.bytes += bytes;
    this.#result.largest = Math.max(this.#result.largest, bytes);
    this.#answers.push(held);
    for (const { field, digest, own } of Paged.decode(held.bare ?? [])) {
      if (this.#bare.has(field)) continue;
      const landed: Landed = {
        field,
        chunks: { kind: "unstarted", row: { digest }, ...(own === undefined ? {} : { own }) },
      };
      this.#bare.set(field, landed);
      this.#result.bytes += DocumentSize.value(landed);
    }
  }

  /** {@link ClaimLaw} {@link Lost} */
  async #claimed(pushed: Sent) {
    const { args } = this;
    const envelope = new Envelopes(args.replicaId, args.contractId).encode(pushed);
    const minted = [...claimedMints(envelope)].map(([lineage, table]) => ({ table, lineage }));
    const found = minted.length === 0 ? [] : await new Lineage(this.ctx.db).hosted(minted);
    const hosted = new Map<string, string>();
    for (const [at, { lineage }] of minted.entries()) {
      const named = found[at];
      if (typeof named === "string") hosted.set(lineage, named);
    }
    return {
      writer: this.#writer,
      ...(args.identity === undefined ? {} : { identity: args.identity }),
      root: args.replicaRoot,
      envelope: claimedEnvelope(envelope, hosted),
      clock: pushed.clock,
      minted: pushed.minted,
      ...(args.from === undefined ? {} : { from: args.from }),
      rows: claimedRows(pushed),
      ...keptRows(pushed),
      acked: args.acked,
      epoch: args.epoch,
    };
  }

  /** {@link Resend}, {@link Born} */
  async #resent(at: number): Promise<number | "end"> {
    await this.#flush(false);
    const resent: (typeof this.args.records)[number][] = [];
    for (const entry of this.args.records.slice(at)) {
      if (this.#through === undefined || entry.pushed.counter > this.#through) break;
      resent.push(entry);
    }
    const admissions = this.#admissions;
    let answered = 0;
    for (const { pushed, resent: roots } of resent) {
      const told = (await admissions.next(await this.#claimed(pushed))).answer();
      if (told === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "a resent record its admission row admits to run");
      if (answered > 0 && this.#over) {
        this.#cut = true;
        break;
      }
      this.#answer({ ...told, rows: [] });
      answered += 1;
      // docs/spec/sync/keys.yaml, Borne
      const keyrings = new Keyrings(this.ctx);
      const unfiled = await keyrings.unfiled(roots ?? []);
      for (const root of unfiled) await keyrings.append(this.ctx, root, true);
      if (unfiled.length > 0) await this.#rooting(this.#roots);
      if (Outcome.cuts(told.outcome, { kind: "pushed" })) {
        this.#reclaimed = Math.max(this.#reclaimed ?? told.readyThrough, told.readyThrough);
        break;
      }
      if (told.held?.each.includes(LETTER.reminted) === true) {
        this.#reclaimed = pushed.counter;
        break;
      }
    }
    return this.#admitted.kind === "viewed" ? this.#end() : answered - 1;
  }

  /** {@link Admitted}, {@link Collected}, {@link Room} */
  async #refuse(
    pushed: Sent,
    error: Refused,
    gone: readonly Dropped[],
    held?: readonly HeldAnswer[],
  ): Promise<void> {
    await this.#flush(false);
    const { ctx } = this;
    for (const row of gone) this.#dropped.set(key(row), row);
    const admissions = this.#admissions;
    const replicas = await admissions.next(await this.#claimed(pushed));
    const told = replicas.answer();
    if (told !== undefined) {
      this.#answer({ ...told, rows: [] });
      return;
    }
    const settled = await replicas.settle(
      Outcome.ran(Outcome.thrown(error)),
      undefined,
      error,
      [],
      held === undefined ? undefined : Judged.encode(held),
    );
    const rooms = new Rooms(ctx);
    const writer = new Writer(new Uint8Array(this.#writer)).hex;
    await rooms.release(writer, pushed.counter);
    await rooms.pass(writer, pushed.claims ?? pushed.failed?.claims ?? []);
    this.#answer({ ...settled, rows: [] });
    if (settled.outcome === Cross.#unbound().outcome) this.#unbounded = true;
    if (Outcome.cuts(settled.outcome, { kind: "pushed" }))
      this.#reclaimed = Math.max(this.#reclaimed ?? settled.readyThrough, settled.readyThrough);
  }

  /** {@link Hold} */
  async #wait(pushed: Sent): Promise<0 | "end"> {
    const rows = new Map<string, { table: string; rowId: string }>();
    for (const { table, rowId } of pushed.held ?? [])
      if (!this.#inserted.has(key({ table, rowId })))
        rows.set(key({ table, rowId }), { table, rowId });
    let wait: NonNullable<Answer["wait"]> | undefined;
    let backlog = 0;
    const controls = new Controls(this.ctx.db);
    for (const { table, rowId } of rows.values()) {
      const control = await controls.row(table, rowId);
      const through = control === null ? ROOT : Controls.through(control);
      const newest = await this.ctx.db
        .query("chunkRows")
        .withIndex("by_row", (q) => q.eq("rowId", rowId))
        .order("desc")
        .first();
      const past = await this.ctx.db
        .query("chunkRows")
        .withIndex("by_row", (q) => q.eq("rowId", rowId).gte("ts", through.ts))
        .take(ROWS + 1);
      const behind = past.filter((row) => pastOrder(logPast(row), through) > 0).length;
      const at = newest === null ? through : logPast(newest);
      backlog += behind;
      if (wait === undefined || behind > wait.backlog)
        wait = { table, rowId, ts: at.ts, seq: at.seq, backlog: behind };
    }
    if (wait === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a held record named no row of its own");
    const waited = this.args.waited;
    Transport.why("held", pushed.counter, backlog, waited?.rows ?? -1);
    if (waited?.counter === pushed.counter && backlog >= waited.rows) {
      await this.#heads?.unrun(pushed);
      await this.#refuse(
        pushed,
        Runs.limited(
          `its held rows' backlog of ${backlog} rows did not shrink below ${waited.rows} since it was held`,
        ),
        [],
      );
      return 0;
    }
    this.#answer({
      outcome: "held",
      readyThrough: this.#through ?? -1,
      rows: [],
      wait: { ...wait, backlog },
    });
    return "end";
  }

  /** {@link Hold}, {@link Born} */
  async #finish(): Promise<CrossAnswer> {
    const folded = await this.#flush(true);
    await new Collect(this.ctx).start(new Pass(this.ctx), [...this.#dropped.values()]);
    await this.#fences.close();
    if (this.#born.size > 0) await this.#birth();
    const { rendered } = this.#patch();
    const owed = [...this.#owed.values()];
    const landed = [...this.#bare.values(), ...this.#landed];
    const caps =
      this.args.caps === true &&
      this.#answers.some((answer) => (answer.effects?.inserts ?? "").length > 0)
        ? (await Secret.open(this.ctx.db)).caps.slice().buffer
        : undefined;
    return {
      answers: this.#answers,
      room: await this.#roomed(),
      ...(landed.length === 0 ? {} : { chunks: Paged.encode(landed) }),
      ...(caps === undefined ? {} : { caps }),
      contexts: this.#contexts,
      segments: Object.entries(this.#spent.wire.spent).map(([name, ms]) => ({ name, ms })),
      final: {
        owed,
        rendered,
        entered: folded?.entered ?? [],
        woken: folded?.woken ?? [],
        removed: [...this.#removed],
        left: [...this.#left.values()],
        gone: [...this.#gone.values()],
        born: [...this.#bornRows.values()],
        units: this.#room.written,
      },
    };
  }

  /** {@link Born} */
  async #birth(): Promise<void> {
    const { db } = this.ctx;
    const snapshot = this.ctx.meta.getSnapshotTs();
    const controls = new Controls(db);
    for (const [field, kind] of this.#born) {
      const { slice, shown } = await logBorn(db, field);
      const tail = new Tail(new View(), new View(), [], shown, undefined, [], snapshot);
      await (await Field.open(db, field, kind, snapshot, tail)).fold(db, slice, false);
      const root = await db
        .query("fieldRoots")
        .withIndex("by_field", (q) => q.eq("field", field))
        .unique();
      const owner = root !== null && Field.stepping(root) ? await controls.field(field) : null;
      const control = owner === null ? null : await controls.row(owner.table, owner.rowId);
      if (owner !== null && control !== null)
        await db.patch("rowControls", control._id, {
          moved: [...(control.moved ?? []), { field, name: owner.name }],
        });
    }
  }

  /** {@link Room} */
  async #roomed(): Promise<number> {
    if (this.#cut) return 0;
    const metrics = await this.#meter.metrics();
    const each =
      this.#ran === undefined
        ? this.#most
        : Meter.most(this.#most, this.#ran, Meter.usage(metrics));
    const line = Meter.plus(Meter.LINE, Meter.SETTLE);
    if (Meter.short(metrics, Meter.plus(line, each)) !== undefined) return 0;
    const answered =
      this.#result.largest === 0
        ? Number.POSITIVE_INFINITY
        : Math.floor((LIMITS.functionResultBytes - this.#result.bytes) / this.#result.largest);
    const left =
      LIMITS.pushContexts -
      this.#contexts -
      LIMITS.settleContexts -
      Math.ceil(this.#born.size / LIMITS.arrayItems);
    const contexts =
      this.#costliest === 0 ? LIMITS.arrayItems : Math.max(1, Math.floor(left / this.#costliest));
    return Math.max(
      0,
      Math.min(LIMITS.arrayItems, answered, contexts, Meter.many(metrics, each, line) + 1),
    );
  }

  static #unbound(this: void): Answer {
    return { outcome: Outcome.told({ kind: "unbound" }), readyThrough: -1, rows: [] };
  }

  static #handle(this: void, handle: string): FunctionHandle<"mutation"> {
    if (!Cross.#handed(handle))
      throw hostedError("EMBEDDED_INVARIANT", "a push's step names no function handle");
    return handle;
  }

  static #handed(this: void, handle: string): handle is FunctionHandle<"mutation"> {
    return handle.startsWith("function://") && handle.length > "function://".length;
  }
}
