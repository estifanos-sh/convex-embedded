import { ConvexError, type Infer, v, type Value } from "convex/values";
import { decodeValue } from "../runtime/context/values";

import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { Writer } from "../sequence/writer";
import { ReplicaName } from "./replicaname";
import { decodeNamed } from "../sequence/room/scope";
import type { Kind } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { Embedded } from "../schema/embedded";
import { type Doc, type Id, type MutationCtx, type QueryCtx } from "./server";
import { DENIED, Keyrings } from "./keyring";
import { Secret } from "./sequenced/secret";
import { Carrier, type Decision } from "./carrier";
import { Pass } from "./pass";
import { Heads } from "./chunked/heads";
import type { Prepared } from "./chunked/push";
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
import { Insertions } from "./sequenced/insertions";
import { Judged } from "./sequenced/judged";
import { Handed } from "./sequenced/handed";
import { Lineage } from "./sequenced/lineage";
import { closedRow, logBorn, logPast, logPrior, ORIGIN as ROOT, pastOrder } from "./sequenced/log";
import { Outcome } from "./outcome";
import { Spent } from "./spent";
import {
  Admissions,
  type Settled as SettledRow,
  type Signer,
  type Viewed,
} from "./sequenced/admissions";
import { Ancestry, type Move } from "./sequenced/ancestry";
import { Replicas } from "./sequenced/replicas";
import { Room as Rooms } from "./room";
import { Stamp } from "./stamp";
import { Tail, tailValidator } from "./sequenced/tail";
import { View } from "./sequenced/view";
import { stamp, Author } from "./sequenced/author";
import { Uploads } from "./uploads";
import type { Carried } from "./carried";
import { Unfiled } from "./unfiled";
import { digest } from "./chunked/version";
import type { pushedValidator } from "./pushed";
import { Row } from "../sequence/fold/row";
import {
  type Deferral,
  type HandedRow,
  type HeldAnswer,
  type HeldValue,
  type Judgment,
} from "../server/batch";
import {
  type CrossAnswer,
  type CrossingArgs,
  Envelopes,
  type Landed,
  type Patch,
  type Pushed as Sent,
  preparedCrossing,
  type Stepped,
  steppedCrossing,
} from "../server/batch";
import { Inserts } from "../server/inserts";
import { Cells } from "../lib/cells";
import { Rows } from "../lib/rows";
import { Runs } from "../server/runs";
import { Transport } from "../server/transport";
import type {
  Born,
  Collected,
  Hold,
  Settled as SettledLaw,
  Snapshot,
} from "../../../../docs/spec/fields/log.yaml";
import type { Admitted, Held, Runs as RunsLaw } from "../../../../docs/spec/mutations/replay.yaml";
import type {
  Bound,
  Claim as ClaimLaw,
  Gap,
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
import type { Line } from "../../../../docs/spec/runtime/limits/transactions.yaml";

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

const unmoved = () =>
  hostedError(
    "EMBEDDED_INVALID_ARGUMENT",
    "A push states a move only with its writer's own push 0, at a counter of the writer it took over.",
  );

/** {@link Ranked}, {@link Departed} */
interface Framed {
  readonly frames: Awaited<ReturnType<Rooms["admit"]>>;
  readonly at: (table: string, rowId: string) => ArrayBuffer | undefined;
  readonly arrives: (table: string, rowId: string) => boolean;
}

/** {@link Ranked}, {@link SupersededLaw}, {@link Audience} */
const framing = async (
  room: Rooms,
  record: Pushed,
  signer: Signer | undefined,
): Promise<Framed> => {
  const pushed = record.room;
  if (pushed === undefined) return { frames: [], at: () => undefined, arrives: () => false };
  await room.moved(pushed.sealed ?? []);
  const frames = await room.admit(
    {
      writer: new Writer(new Uint8Array(record.writer)).hex,
      counter: record.envelope.mutationId,
      ...(record.moved === undefined ? {} : { moved: record.moved }),
    },
    pushed.frames ?? [],
    signer,
  );
  const rooms = new Rows<string>();
  for (const { table, rowId, room: named } of pushed.units ?? [])
    if (named !== undefined) rooms.set(table, rowId, named);
  const arrived = new Cells();
  for (const { room: framed, arrivals } of pushed.frames ?? [])
    for (const { table, rowId } of arrivals ?? []) arrived.add(table, rowId, framed);
  const accounted = frames.find(({ room: framed }) => decodeNamed(framed).kind === "account");
  const framedAt = (table: string, rowId: string) => {
    const named = rooms.get(table, rowId);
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
    return frame !== undefined && arrived.has(table, rowId, frame.room);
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
  for (const { table, rowId, units, placed } of pushed.units ?? [])
    room.holds(table, rowId, units ?? [], placed);
  const rows = new Rows<true>();
  for (const { table, rowId } of pushed.units ?? []) rows.set(table, rowId, true);
  const units = [
    ...(pushed.units ?? []).filter(({ cells }) => cells.length > 0),
    ...(record.rendering
      ? record.fields.flatMap(({ owner, refused }) =>
          refused === true || !rows.has(owner.table, owner.rowId)
            ? []
            : [{ ...owner, unit: owner.name, cells: [owner.name] }],
        )
      : []),
  ];
  const counter = record.envelope.mutationId;
  if (pushed.read !== undefined) {
    const wrote = new Cells();
    for (const { table, rowId, cells } of units)
      for (const cell of cells) wrote.add(table, rowId, cell);
    const read = new Cells();
    for (const { table, id, cell } of pushed.read) read.add(table, id, cell);
    await room.claim({ writer, counter }, pushed.claims ?? [], wrote, read);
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
  const rows = new Rows<true>();
  for (const { owner } of fields) rows.set(owner.table, owner.rowId, true);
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
  }: { replicas: Replicas; admissions: Admissions; insertions: Insertions },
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
    new Writer(new Uint8Array(args.writer)),
    args.identity,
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
      const disclosed = capabilities.refusal(args.identity, named.owner, upTo, cap) === undefined;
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
type Answer = CrossAnswer["answers"][number];
type Entry = NonNullable<CrossingArgs["record"]>;
/** {@link Admitted} {@link Resend} {@link Born} */
type Admitted =
  | { readonly kind: "unread" }
  | { readonly kind: "asked"; readonly admissions: Admissions }
  | { readonly kind: "viewed"; readonly admissions: Admissions };
type Owed = Stepped["owed"][number];
type Render = Patch["rendered"][number];

/** {@link Hold} */
interface Unflushed {
  readonly pushed: Sent;
  readonly ran: Ran;
  readonly verdicts: readonly HeldAnswer[];
}

/** {@link Hold}, {@link Admitted}, {@link Held}, {@link RunsLaw}, {@link Line}, {@link Sealed}, {@link Resend}, {@link Reasked} */
export class Cross {
  readonly #spent = new Spent();
  readonly #writer: ArrayBuffer;
  /** {@link Ranked} */
  readonly #room: Rooms;
  /** {@link Shared} */
  readonly #insertions: Insertions;
  /** {@link Hold} */
  readonly #answers: Answer[] = [];
  /** {@link Admitted}, {@link Resend} */
  #admitted: Admitted = { kind: "unread" };
  #reclaimed: number | undefined;
  /** {@link Snapshot} */
  readonly #snapped = new Rows<HandedRow>();
  readonly #minted = new Map<string, string>();
  /** {@link Born} */
  readonly #inserted = new Rows<true>();
  /** {@link Born} */
  readonly #born = new Map<string, Kind>();
  readonly #landed: Landed[] = [];
  readonly #bare = new Map<string, Landed>();
  /** {@link Hold} */
  readonly #owed = new Rows<Owed>();
  readonly #rendered: Render[] = [];
  #heads: Heads | undefined;
  /** {@link Hold} */
  readonly #left = new Rows<Map<string, HeldValue>>();
  readonly #gone = new Rows<{ table: string; rowId: string }>();
  /** {@link Collected} */
  readonly #dropped = new Rows<Dropped>();
  readonly #bornRows = new Rows<Stepped["born"][number]>();
  readonly #spelled = new Map<string, string>();
  readonly #removed = new Cells();
  /** docs/spec/sync/pages.yaml, Unreturned */
  #named: Doc<"admissions"> | null | undefined;

  constructor(
    private readonly ctx: MutationCtx,
    private readonly args: CrossingArgs,
  ) {
    this.#writer = ReplicaName.held(args.replicaId).writer.bytes.slice().buffer;
    for (const row of Paged.decode(args.rows)) this.#snapped.set(row.table, row.rowId, row);
    this.#room = new Rooms(ctx);
    for (const [table, rowId, { row }] of this.#snapped.entries()) {
      const { units, room } = Embedded.decode(row);
      this.#room.holds(table, rowId, units, room);
    }
    this.#insertions = new Insertions(ctx.db);
  }

  async run(): Promise<CrossAnswer> {
    const { args } = this;
    const { record } = args;
    const partition = args.identity ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    // docs/spec/sync/peers.yaml, Moved
    if (
      (args.from !== undefined || args.succeeds !== undefined) &&
      (record?.pushed.counter !== 0 || args.carried === true)
    )
      throw unmoved();
    if (
      (args.partition === undefined ? args.acked < 0 : args.partition !== partition) ||
      !(await this.#admit())
    )
      return await this.#unbind();
    if (
      record !== undefined &&
      (this.#through === undefined || record.pushed.counter > this.#through)
    )
      for (const { table, localId } of Inserts.decode(record.pushed.inserts))
        this.#inserted.set(table, localId, true);
    const { held } = args;
    if (held !== undefined && record !== undefined)
      this.#heads = new Heads(
        this.ctx,
        {
          ...held,
          ...(args.identity === undefined ? {} : { identity: args.identity }),
        },
        Paged.decode(args.places),
        record.pushed.held ?? [],
        this.#inserted,
        this.#room,
      );
    if (
      this.#admitted.kind === "unread" &&
      (record !== undefined || args.partition === undefined)
    ) {
      let viewed: Viewed | undefined;
      let named;
      try {
        if (record === undefined) named = await Replicas.named(this.ctx.db, args.replicaId);
        else {
          viewed =
            this.#heads === undefined
              ? await Admissions.view(this.ctx, new Writer(new Uint8Array(this.#writer)).hex)
              : await this.#heads.view();
          named = viewed.admission;
        }
      } catch (error) {
        if (Unpushed.decode(error)?.kind !== "unsnapshot") throw error;
        return await this.#finish(undefined);
      }
      if (
        args.partition === undefined &&
        !(await Replicas.binds(this.ctx.db, named, args.replicaRoot, args.identity))
      )
        return await this.#unbind();
      this.#named = named;
      if (viewed !== undefined)
        this.#admitted = {
          kind: "viewed",
          admissions: new Admissions(this.ctx, undefined, viewed),
        };
    }
    // docs/spec/fields/ids.yaml, Prefix; docs/spec/mutations/admission.yaml, Bound
    if (
      (args.retired ?? []).length > 0 &&
      (args.partition === undefined ||
        (await Replicas.binds(
          this.ctx.db,
          await Replicas.named(this.ctx.db, args.replicaId),
          args.replicaRoot,
          args.identity,
        )))
    )
      await Replicas.seal(this.ctx, {
        ...(args.identity === undefined ? {} : { identity: args.identity }),
        root: args.replicaRoot,
        retired: args.retired ?? [],
      });
    return await this.#finish(record === undefined ? undefined : await this.#record(record));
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
      this.#answer({ ...told, rows: [] });
      if (Outcome.cuts(told.outcome, { kind: "asked" }))
        this.#reclaimed = Math.max(this.#reclaimed ?? told.readyThrough, told.readyThrough);
    }
    return true;
  }

  /** {@link Bound} */
  async #unbind(): Promise<CrossAnswer> {
    const { asked = [], record } = this.args;
    for (const _ of [...asked, ...(record === undefined ? [] : [record])])
      this.#answer(Cross.#unbound());
    return { ...(await this.#finish(undefined)), bound: { kind: "unbound" } };
  }

  /** docs/spec/sync/pages.yaml, Unreturned */
  get #filed(): CrossAnswer["bound"] {
    const root = Replicas.filed(
      this.#admitted.kind === "unread" ? this.#named : this.#admitted.admissions.admission,
      this.args.replicaRoot,
      this.args.identity,
    );
    return root === undefined ? { kind: "unfiled" } : { kind: "filed", root };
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

  /** {@link RunsLaw} */
  async #record({ pushed, unrun, resent, stood }: Entry): Promise<Unflushed | undefined> {
    const filed = this.#through !== undefined && pushed.counter <= this.#through;
    if ((this.#reclaimed !== undefined || filed) && this.#inside)
      throw Unfiled.encode({ kind: "judged", judgment: { kind: "again" } });
    if (this.#reclaimed !== undefined) {
      this.#answer({
        outcome: Outcome.told({ kind: "after" }),
        readyThrough: this.#reclaimed,
        rows: [],
      });
      return undefined;
    }
    if (filed) {
      await this.#resent(pushed, resent ?? [], stood ?? []);
      return undefined;
    }
    if (unrun !== undefined) {
      await this.#refuse(pushed, unrun.error, unrun.gone);
      return undefined;
    }
    const { run } = this.args;
    if (run?.kind === "judged") {
      await this.#judge(pushed, run.judgment);
      return undefined;
    }
    let prepared: readonly Prepared[] = [];
    const heads = this.#heads;
    if (heads !== undefined && (pushed.held ?? []).length > 0) {
      const preparing = this.#spent.now();
      let preparation;
      try {
        preparation = await heads.prepare(pushed, this.#hosted);
      } catch (error) {
        const unpush = Unpushed.decode(error);
        if (unpush?.kind === "held" && this.#answers.length === 0) await this.#wait(pushed);
        if (unpush?.kind === "held" || unpush?.kind === "unsnapshot") return undefined;
        throw error;
      }
      this.#spent.add("prepare", preparing);
      if (preparation.kind === "refused") {
        const { error, held } = heads.reject(pushed);
        await this.#judge(pushed, { kind: "refused", error, held: [...held] });
        return undefined;
      }
      prepared = preparation.held;
    }
    if (run?.kind === "thrown") {
      const { error, audiences, argued, files } = run.thrown;
      await this.#judge(
        pushed,
        (await this.#judged(pushed, prepared, argued, files, audiences)) ?? {
          kind: "refused",
          error,
        },
      );
      return undefined;
    }
    const ran = await this.#step(pushed, prepared);
    if (ran === undefined) {
      if (heads !== undefined && (pushed.held ?? []).length > 0) await heads.unrun(pushed);
      return undefined;
    }
    this.#learn(ran, pushed);
    if (heads !== undefined && ran.held !== undefined)
      heads.left(ran.held.left, (id) => this.#minted.get(id));
    const verdicts =
      heads === undefined || ran.held === undefined || (pushed.held ?? []).length === 0
        ? []
        : await heads.judge(pushed, prepared, ran.held.held, ran.held.wrote, this.#hosted);
    if (heads !== undefined && ran.held?.hosted !== undefined)
      await heads.hosted(ran.held.hosted, pushed.counter, (id) => this.#minted.get(id));
    if (heads !== undefined && ran.held !== undefined && ran.push.rendering)
      for (const { field, table, rowId, name, left } of ran.held.held) {
        if (left.kind === "removed" || this.#bornRows.has(table, rowId)) continue;
        const value = await heads.shown(field, this.#hosted);
        this.#rendered.push({ table, rowId, field: name, value });
      }
    return { pushed, ran, verdicts };
  }

  /** {@link Respelled} */
  readonly #hosted = (id: string): string | undefined => this.#spelled.get(id);

  /** {@link Hold}, docs/spec/sync/push.yaml, Resent */
  async #step(pushed: Sent, prepared: readonly Prepared[]): Promise<Ran | undefined> {
    const { run } = this.args;
    await this.#moved(pushed);
    switch (run?.kind) {
      case "ran": {
        const ran = steppedCrossing.decode(run.ran);
        await this.#check(pushed, prepared, ran);
        return ran;
      }
      case "prepare": {
        const step = decodeValue(
          preparedCrossing.encode({
            argued: prepared.flatMap(({ argument, expected }) =>
              argument === undefined ? [] : [{ argument, value: expected ?? null }],
            ),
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
          }),
        );
        if (step === undefined)
          throw hostedError("EMBEDDED_INVARIANT", "a prepared record's step is no value");
        throw Unfiled.encode({ kind: "prepared", step });
      }
      case "thrown":
      case "judged":
      case undefined:
        throw hostedError("EMBEDDED_INVARIANT", `a push crossed for ${pushed.functionName} unrun`);
    }
  }

  /** docs/spec/fields/log.yaml, Prepared; docs/spec/files/storage.yaml, Replayed: whether the run
   * was handed an argument or stored a file other than the one its crossing prepares. */
  async #stale(
    pushed: Sent,
    prepared: readonly Prepared[],
    argued: Ran["argued"],
    claims: Ran["files"],
  ): Promise<boolean> {
    const handed = new Map(argued.map(({ argument, digest }) => [argument, digest]));
    const files = await this.#files(pushed, claims);
    return (
      prepared.some(
        ({ argument, expected }) =>
          argument !== undefined && handed.get(argument) !== digest(expected ?? null),
      ) ||
      claims.some(
        ({ sha256, size }, at) => files[at]?.sha256 !== sha256 || files[at]?.size !== size,
      )
    );
  }

  /** {@link Hold}, {@link Rooted}, docs/spec/fields/log.yaml, Prepared; docs/spec/files/storage.yaml, Replayed */
  async #check(pushed: Sent, prepared: readonly Prepared[], ran: Ran): Promise<void> {
    const judged = await this.#judged(pushed, prepared, ran.argued, ran.files, ran.audiences);
    if (judged !== undefined) await this.#judge(pushed, judged);
  }

  /** {@link Hold}, {@link Rooted}, docs/spec/fields/log.yaml, Prepared: `stale` where the run was
   * handed an argument or stored a file other than the one its crossing prepares, a prepared-first
   * record's refused for it, else its audit's refusal. */
  async #judged(
    pushed: Sent,
    prepared: readonly Prepared[],
    argued: Ran["argued"],
    files: Ran["files"],
    audiences: readonly Deferral["root"][],
  ): Promise<Extract<Judgment, { kind: "stale" | "refused" }> | undefined> {
    const stale = await this.#stale(pushed, prepared, argued, files);
    if (stale && pushed.prepared !== true) return { kind: "stale" };
    if (stale)
      return {
        kind: "refused",
        error: await Runs.refusal(
          this.ctx,
          hostedError("EMBEDDED_INVARIANT", "a record prepared first went stale"),
          undefined,
        ),
      };
    const error = await this.#audited(audiences);
    return error === undefined ? undefined : { kind: "refused", error };
  }

  /** {@link Hold}: inside a record's nested call, `judgment` thrown for its push to file outside
   * it; outside, filed. */
  async #judge(pushed: Sent, judgment: Judgment): Promise<void> {
    if (this.#inside) throw Unfiled.encode({ kind: "judged", judgment });
    switch (judgment.kind) {
      case "stale":
        this.#answer({ outcome: "stale", readyThrough: this.#through ?? -1, rows: [] });
        return;
      case "held":
        this.#answer({
          outcome: "held",
          readyThrough: this.#through ?? -1,
          rows: [],
          wait: judgment.wait,
        });
        return;
      case "refused":
        await this.#refuse(pushed, judgment.error, [], judgment.held);
        return;
      case "again":
        return;
    }
  }

  /** {@link Hold}: whether this crossing runs inside a record's nested call. */
  get #inside(): boolean {
    const kind = this.args.run?.kind;
    return kind === "ran" || kind === "thrown";
  }

  /** {@link Rooted} */
  async #audited(audiences: readonly Deferral["root"][]): Promise<Refused | undefined> {
    const keyrings = new Keyrings(this.ctx);
    for (const { table, row, refuse, message } of audiences)
      if (refuse.includes(await keyrings.rooted(table, row)))
        return await Runs.refusal(
          this.ctx,
          hostedError("EMBEDDED_INVALID_ARGUMENT", message),
          undefined,
        );
    return undefined;
  }

  /** {@link Files} */
  async #files(
    pushed: Sent,
    stored: readonly { storageId: string }[] = pushed.files,
  ): Promise<(Carried | null)[]> {
    if (stored.length === 0) return [];
    await new Stamp(this.ctx.db).ensure();
    return await Uploads.carried(
      this.ctx.db,
      {
        ...(this.args.identity === undefined ? {} : { identity: this.args.identity }),
        replicaId: ReplicaName.held(this.args.replicaId).id,
      },
      stored.map(({ storageId }) => storageId),
    );
  }

  #learn(ran: Ran, pushed: Sent): void {
    for (const { table, id, localId } of new Inserts(pushed.inserts).taken(
      ran.push.effects?.inserts ?? "",
    )) {
      this.#minted.set(id, localId);
      if (this.#inserted.has(table, localId)) this.#inserted.set(table, id, true);
    }
    for (const row of ran.dropped) this.#dropped.set(row.table, row.rowId, row);
    for (const owed of ran.owed) this.#owed.set(owed.table, owed.id, owed);
    for (const row of ran.born) this.#bornRows.set(row.table, row.rowId, row);
    const { held } = ran;
    if (held === undefined) return;
    for (const leaving of held.left) {
      const names = this.#left.get(leaving.table, leaving.rowId);
      if (names === undefined)
        this.#left.set(leaving.table, leaving.rowId, new Map([[leaving.name, leaving]]));
      else names.set(leaving.name, leaving);
    }
    for (const row of held.gone) this.#gone.set(row.table, row.rowId, row);
    for (const { id, lineage } of held.spelled) this.#spelled.set(lineage, id);
    for (const { table, rowId, name, left } of held.held)
      if (left.kind === "removed") this.#removed.add(table, rowId, name);
  }

  /** {@link SettledLaw}, {@link Hold} */
  async #flush(
    pending: Unflushed | undefined,
  ): Promise<Awaited<ReturnType<Heads["log"]>> | undefined> {
    const { ctx } = this;
    if (this.#admitted.kind === "unread") return undefined;
    const logging = this.#spent.now();
    const admissions = this.#admissions;
    let answered: Awaited<ReturnType<typeof logged>> | undefined;
    if (pending !== undefined) {
      const { tails: sent, hosted, ...unclaimed } = pending.ran.push;
      const record = {
        ...unclaimed,
        envelope: claimedEnvelope(
          new Envelopes(this.args.replicaId, this.args.contractId).encode(pending.pushed),
          new Map(hosted.map(({ lineage, id }) => [lineage, id])),
        ),
      };
      const handed = new Map<string, Handed>();
      for (const { field, tail } of sent)
        handed.set(field, (handed.get(field) ?? new Handed()).merge(tail));
      const tails = await Author.handed(
        ctx.db,
        ctx.meta.getSnapshotTs(),
        [...handed].map(([field, tail]) => ({ field, tail: tail.wire })),
      );
      const replicas = await admissions.next({ ...record, ...this.#gap });
      const framed = await framing(this.#room, record, admissions.signer);
      answered = await logged(
        ctx,
        record,
        tails,
        { replicas, admissions, insertions: this.#insertions },
        this.#spent,
        framed.at,
      );
      const { signer } = this.#room;
      if (signer !== undefined) admissions.settle({ signer });
      await roomed(this.#room, record, framed);
      // docs/spec/sync/keys.yaml, Borne
      if (record.roots !== undefined) {
        const decided = await new Carrier(record.roots, record.stood ?? []).decide(
          new Keyrings(ctx),
          record.effects?.inserts ?? "",
        );
        if (decided.kind === "denied") throw hostedError("EMBEDDED_INVALID_ARGUMENT", DENIED);
        await Cross.#root(ctx, decided);
      }
      for (const { principal, table, row } of record.admits ?? [])
        await new Keyrings(ctx).admit(ctx, principal, table, row);
    }
    const folded =
      this.#heads === undefined
        ? undefined
        : await this.#heads.log(
            admissions,
            pending === undefined || pending.ran.push.rendering
              ? undefined
              : (pending.ran.push.woken ?? []),
          );
    await admissions.file();
    await admissions.close();
    this.#spent.add("log", logging);
    if (pending !== undefined && answered !== undefined) await this.#settled(pending, answered);
    if (folded !== undefined)
      for (const landed of Paged.decode(folded.landed)) this.#landed.push(landed);
    return folded;
  }

  async #settled(
    { pushed, ran, verdicts }: Unflushed,
    {
      rendered,
      tails: _tails,
      born,
      admission: _admission,
      ...answered
    }: Awaited<ReturnType<typeof logged>>,
  ): Promise<void> {
    const births = new Set(Paged.decode(born));
    for (const { field, kind } of ran.kinds)
      if (births.has(field)) this.#born.set(field, ensureKind(kind));
    const digests = new Map(ran.digests.map(({ field, digest }) => [field, digest]));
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
      this.#rendered.push({
        table: owner.table,
        rowId: owner.rowId,
        field: owner.name,
        ...(await Cross.#rendering(this.ctx.db, base, cuts)),
      });
    }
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
    this.#answers.push(held);
    for (const { field, digest, own } of Paged.decode(held.bare ?? [])) {
      if (this.#bare.has(field)) continue;
      this.#bare.set(field, {
        field,
        chunks: { kind: "unstarted", row: { digest }, ...(own === undefined ? {} : { own }) },
      });
    }
  }

  /** {@link Moved} */
  async #moved(pushed: Sent): Promise<Move | undefined> {
    const { from, succeeds } = this.args;
    if (from === undefined && succeeds === undefined) return undefined;
    if (
      pushed.counter !== 0 ||
      this.args.carried === true ||
      from === undefined ||
      succeeds === undefined ||
      !Number.isSafeInteger(from) ||
      from < 0
    )
      throw unmoved();
    const [row, next] = await Promise.all([
      Replicas.row(this.ctx.db, succeeds),
      Ancestry.next(this.ctx.db, succeeds),
    ]);
    const writer = new Writer(new Uint8Array(this.#writer)).hex;
    if (
      row?.prefix === undefined ||
      row.root !== this.args.replicaRoot ||
      row.identity !== this.args.identity ||
      (next !== undefined && next.writer.hex !== writer)
    )
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "A push's move names no admitted writer of its root, or one another writer took over.",
      );
    return { from, succeeds };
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
    const moved = await this.#moved(pushed);
    return {
      writer: this.#writer,
      ...(args.identity === undefined ? {} : { identity: args.identity }),
      root: args.replicaRoot,
      envelope: claimedEnvelope(envelope, hosted),
      clock: pushed.clock,
      minted: pushed.minted,
      ...(moved === undefined ? {} : { moved }),
      rows: claimedRows(pushed),
      ...keptRows(pushed),
      acked: args.acked,
      epoch: args.epoch,
      ...(args.replayed === undefined ? {} : { replayed: args.replayed }),
      ...this.#gap,
    };
  }

  /** {@link Gap} */
  get #gap(): { replayed?: true; first?: true } {
    const { replayed, asked = [] } = this.args;
    return replayed === true && asked.length === 0 ? { replayed, first: true } : {};
  }

  /** {@link Resend}, {@link Born} */
  async #resent(
    pushed: Sent,
    roots: NonNullable<Entry["resent"]>,
    stood: NonNullable<Entry["stood"]>,
  ): Promise<void> {
    const replicas = await this.#admissions.next(await this.#claimed(pushed));
    const told = replicas.answer();
    if (told === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a resent record its admission row admits to run");
    this.#answer({ ...told, rows: [] });
    const receipt = replicas.exact;
    await Cross.#root(
      this.ctx,
      await new Carrier(roots, stood).decide(
        new Keyrings(this.ctx),
        receipt === undefined || receipt.error !== undefined
          ? undefined
          : (receipt.effects?.inserts ?? ""),
      ),
    );
  }

  /** docs/spec/sync/keys.yaml, Borne */
  static async #root(this: void, ctx: MutationCtx, decided: Decision): Promise<void> {
    if (decided.kind === "denied") return;
    const keyrings = new Keyrings(ctx);
    for (const call of await keyrings.unfiled(decided.calls))
      await keyrings.append(ctx, call, decided);
  }

  /** {@link Admitted}, {@link Collected} */
  async #refuse(
    pushed: Sent,
    error: Refused,
    gone: readonly Dropped[],
    held?: readonly HeldAnswer[],
  ): Promise<void> {
    const { ctx } = this;
    for (const row of gone) this.#dropped.set(row.table, row.rowId, row);
    const replicas = await this.#admissions.next(await this.#claimed(pushed));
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
  }

  /** {@link Hold} */
  async #wait(pushed: Sent): Promise<void> {
    const rows = Rows.distinct(
      (pushed.held ?? []).flatMap(({ table, rowId }) =>
        this.#inserted.has(table, rowId) ? [] : [{ table, rowId }],
      ),
    );
    let wait: NonNullable<Answer["wait"]> | undefined;
    let backlog = 0;
    const controls = new Controls(this.ctx.db);
    for (const { table, rowId } of rows) {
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
      await this.#judge(pushed, {
        kind: "refused",
        error: Runs.limited(
          `its held rows' backlog of ${backlog} rows did not shrink below ${waited.rows} since it was held`,
        ),
      });
      return;
    }
    await this.#judge(pushed, { kind: "held", wait: { ...wait, backlog } });
  }

  /** {@link Hold}, {@link Born} */
  async #finish(pending: Unflushed | undefined): Promise<CrossAnswer> {
    if (this.#inside && pending === undefined)
      throw Unfiled.encode({ kind: "judged", judgment: { kind: "again" } });
    const folded = await this.#flush(pending);
    await new Collect(this.ctx).start(
      new Pass(this.ctx),
      [...this.#dropped.entries()].map(([, , row]) => row),
    );
    if (this.#born.size > 0) await this.#birth();
    const owed = [...this.#owed.entries()].map(([, , row]) => row);
    const landed = [...this.#bare.values(), ...this.#landed];
    const caps =
      this.args.caps === true &&
      this.#answers.some((answer) => (answer.effects?.inserts ?? "").length > 0)
        ? (this.#admitted.kind === "unread"
            ? await Secret.open(this.ctx.db)
            : await this.#admitted.admissions.secret()
          ).caps.slice().buffer
        : undefined;
    return {
      answers: this.#answers,
      ...(landed.length === 0 ? {} : { chunks: Paged.encode(landed) }),
      ...(caps === undefined ? {} : { caps }),
      contexts: pending === undefined ? 0 : 1 + pending.ran.contexts,
      bound: this.#filed,
      segments: Object.entries(this.#spent.wire.spent).map(([name, ms]) => ({ name, ms })),
      final: {
        owed,
        rendered: this.#rendered,
        entered: folded?.entered ?? [],
        woken: folded?.woken ?? [],
        removed: [...this.#removed.entries()].map(([table, id, name]) => ({ table, id, name })),
        left: [...this.#left.entries()].flatMap(([, , names]) => [...names.values()]),
        gone: [...this.#gone.entries()].map(([, , row]) => row),
        born: [...this.#bornRows.entries()].map(([, , row]) => row),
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

  static #unbound(this: void): Answer {
    return { outcome: Outcome.told({ kind: "unbound" }), readyThrough: -1, rows: [] };
  }
}
