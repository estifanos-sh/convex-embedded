import { ConvexError, type Infer, type Value } from "convex/values";

import { EmbeddedError, hostedError, hostedFailure } from "../lib/error";
import { record } from "../lib/record";
import { Editor } from "../merge/editor";
import { Nested } from "../merge/nested";
import { Structure } from "../merge/structure";
import { Arena } from "./merge/arena";
import { bytesHash } from "../lib/hash";
import { Addresses } from "../lib/address";
import { Fan } from "./fan";
import { Ledger } from "./ledger";
import { Effects } from "./merge/effect";
import {
  SEED_ACTOR,
  hostedActor,
  hostedEffect,
  sameBytes,
  unbinary,
  unbuffer,
} from "../merge/identity";
import { inadmissible } from "../merge/inadmissible";
import { ADMISSION_CODES, Refusal } from "../merge/refusal";
import { Admission, type Following, type Placed } from "./merge/admission";
import { Rows } from "./merge/rows";
import { Tallies } from "./merge/tallies";
import { Materialize } from "./materialize";
import { Copies } from "./copies";
import { fits } from "../merge/limits";
import { Writer } from "./merge/writer";
import { FieldEngine, Update, groupId, rootKind } from "./merge/engine";
import { Frame } from "../merge/frame";
import { Fields } from "./merge/field";
import type {
  commitRequestValidator,
  editRequestValidator,
  editedValidator,
  mergeEffectValidator,
  mirroredValidator,
  settlementValidator,
  writeRequestValidator,
  writtenValidator,
} from "./model";
import type { Doc, Id, MutationCtx } from "./server";
import { MAX_SOURCE_EFFECTS } from "./bounds";

type Field = Doc<"fields">;
type Request = Infer<typeof commitRequestValidator>;
type Settlement = Infer<typeof settlementValidator>;
type MergeEffect = Infer<typeof mergeEffectValidator>;
type EditRequest = Infer<typeof editRequestValidator>;
type Edited = Infer<typeof editedValidator>;
type WriteRequest = Infer<typeof writeRequestValidator>;
type Written = Infer<typeof writtenValidator>;

type Target = { table: string; rowId: string };
type Witnesses = Extract<Request, { kind: "apply" }>["witnesses"];

type Mirror = Infer<typeof mirroredValidator>;

/** The actor an effect's first group names: the author of its groups, which must all share it. */
const actorOf = (frames: readonly Frame[] | Refusal): string | undefined =>
  Array.isArray(frames) ? frames[0]?.group.actorId : undefined;

/** An effect's id is a SHA-256 digest: of the device's commit, or of a hosted writer's group. */
const EFFECT_ID_BYTES = 32;

/** An effect is stored as one Convex document, which holds at most 1 MiB. */
const MAX_MERGE_PAYLOAD_BYTES = 1_048_576;
const MAX_MERGE_WITNESSES = 8192;

/**
 * The frames an effect's payload carries, or the refusal of bytes that are no update: such an
 * effect is refused by its own admission, in its turn.
 */
const framesOf = (payload: ArrayBuffer): readonly Frame[] | Refusal => {
  try {
    return Update.decode(new Uint8Array(payload)).frames;
  } catch (error) {
    if (error instanceof Refusal) return error;
    throw error;
  }
};

/**
 * One replicated mutation's push: its settlement recorded against the replica's ledger, its
 * merge effects appended to their fields' logs, and its retained revisions written — or the settlement it already has when the push is a replay.
 */
export class Commit {
  readonly #fields: Fields<MutationCtx>;
  readonly #effects: Effects<MutationCtx>;
  /** What this commit placed on each field, applied to its arena once the commit placed it all. */
  readonly #pending = new Map<
    Id<"fields">,
    { field: Field; bytes: number; frames: Frame[]; placed: Placed[] }
  >();
  readonly #ledger: Ledger<MutationCtx>;
  /** Each field's tallies, read once for every effect this commit places on it. */
  readonly #tallies = new Map<Id<"fields">, Tallies<MutationCtx>>();
  /** The arena pages this call read and wrote, so it reads each one once. */
  readonly #arena: Arena<MutationCtx>;

  constructor(private readonly ctx: MutationCtx) {
    this.#arena = new Arena(ctx);
    this.#fields = new Fields(ctx, this.#arena);
    this.#effects = new Effects(ctx);
    this.#ledger = new Ledger(ctx);
  }

  async apply(request: Request): Promise<{ settlement: Settlement; mirror: Mirror[] }> {
    this.#bounds(request);
    // The fields the effects address are independent of the replay checks, so their rows are
    // read in the same round as the ledger rather than one round later, effect by effect.
    const addresses = new Addresses();
    const fields = new Map<number, Promise<Field | null>>();
    if (request.kind === "apply") {
      for (const effect of request.merge) {
        const key = addresses.get(effect.table, effect.rowId, effect.field);
        if (!fields.has(key)) fields.set(key, this.#fields.read(effect));
      }
    }
    const [, replayPrior, logicalPrior, token] = await Promise.all([
      this.#ledger.progress(
        request.identity,
        request.replicaId,
        request.commitSeq,
        request.consumedSeq,
      ),
      this.#ledger.replay(request.identity, request.replayId),
      // A first attempt carries its mutation id as its replay id, and a retry only ever follows
      // a settled attempt, so the replay probe already finds any row this mutation has.
      request.replayId === request.settlement.mutationId
        ? null
        : this.#ledger.logical(request.identity, request.settlement.mutationId),
      this.#ledger.token(request.tokenHash),
      ...fields.values(),
    ]);
    if (token && token.fingerprint !== request.fingerprint) {
      throw new ConvexError({
        code: "EMBEDDED_REPLAY_TOKEN_REUSE",
        message: "Replay token was reused for a different mutation.",
      });
    }
    if (replayPrior) {
      const outcome = replayPrior.settlement.outcome;
      const same =
        replayPrior.logicalFingerprint === request.logicalFingerprint &&
        (replayPrior.fingerprint === request.fingerprint || outcome === "applied");
      if (!same) this.#reused(outcome);
      this.#duplicate(replayPrior.settlement);
    }
    if (logicalPrior) {
      if (logicalPrior.logicalFingerprint !== request.logicalFingerprint)
        this.#reused(logicalPrior.settlement.outcome);
      if (logicalPrior.settlement.outcome === "applied") this.#duplicate(logicalPrior.settlement);
    }

    if (request.kind === "apply") {
      const owner = Effects.owner(request.identityKey, request.replicaRoot);
      const lineages = new Map(
        (request.lineages ?? []).map(({ ordinal, lineage }) => [ordinal, lineage]),
      );
      for (const insert of request.settlement.inserts) {
        await this.#fields.insert(
          insert,
          request.settlement.mutationId,
          { identityKey: request.identityKey, owner },
          lineages.get(insert.ordinal),
        );
      }
      const targets = request.changes.map(({ table, rowId }) => ({ table, rowId }));
      await this.#witness(owner, request.witnesses, targets);
      await this.#fields.detach(request.changes.filter((change) => change.op === "del"));
      const ordinals = new Map<number, number>();
      const carried = request.merge.map(({ payload }) => framesOf(payload));
      // Each group a field's effects carry, by the last effect that carries it.
      const last = new Map<number, Map<string, number>>();
      for (const [index, effect] of request.merge.entries()) {
        const key = addresses.get(effect.table, effect.rowId, effect.field);
        const groups = last.get(key) ?? new Map<string, number>();
        last.set(key, groups);
        const frames = carried[index];
        if (Array.isArray(frames)) for (const { group } of frames) groups.set(group.id, index);
      }
      for (const [index, effect] of request.merge.entries()) {
        const actor = actorOf(carried[index] ?? []);
        if (actor !== undefined && hostedActor(actor) !== undefined) {
          throw inadmissible("actorMismatch");
        }
        // Empty bytes are refused `truncated` by `#write`, as every other ingest path answers.
        if (effect.payload.byteLength > 0 && !sameBytes(effect.hash, bytesHash(effect.payload))) {
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            "merge effect hash does not match its causal bytes.",
          );
        }
        const key = addresses.get(effect.table, effect.rowId, effect.field);
        const ordinal = ordinals.get(key) ?? 0;
        ordinals.set(key, ordinal + 1);
        const groups = last.get(key);
        const following = { has: (id: string) => (groups?.get(id) ?? -1) > index };
        const written = await this.#write(
          effect,
          carried[index] ?? [],
          ordinal,
          request.settlement,
          targets,
          (await fields.get(key)) ?? null,
          following,
          owner,
        );
        fields.set(key, Promise.resolve(written));
      }
      await this.#apply();
      await new Fan(this.ctx).schedule(request.changed);
    }
    const settlement: Settlement = {
      ...request.settlement,
      merge:
        request.kind === "apply"
          ? request.merge.map(({ effectId, table, rowId, field, kind, hash }) => ({
              effectId,
              table,
              rowId,
              field,
              kind,
              hash,
            }))
          : [],
      authoritative: request.changes,
    };
    // Each row whose fields a group moved keeps its copy for hosted reads, written here once the
    // arena holds the groups; the caller's searched texts take the values it wrote.
    const mirror = request.kind === "apply" ? await new Copies(this.ctx).write(request.copies) : [];
    if (settlement.outcome === "rebase") return { settlement, mirror };
    return { settlement: await this.#ledger.write(request, settlement, token), mirror };
  }

  /**
   * Author the edits a mutation no device ran made to one field, as the field's hosted
   * writer, standing on everything the field holds, and place the group through the same admission
   * as a device's, all in the mutation's transaction. The group is the one `writer` named.
   */
  async edit(request: EditRequest): Promise<Edited> {
    const { next, frame } = await new Writer(this.ctx, this.#arena).author(
      request,
      new Uint8Array(request.plan),
      new Uint8Array(request.group),
    );
    const payload = frame.bytes.slice().buffer;
    await this.#write(
      {
        effectId: hostedEffect(frame.group.id),
        table: request.table,
        rowId: request.rowId,
        field: request.field,
        kind: request.kind,
        payload,
        hash: bytesHash(payload),
        intent: { op: "merge" },
      },
      [frame],
      0,
      undefined,
      [],
      next.found,
      new Set(),
      undefined,
    );
    await this.#apply();
    return { update: payload };
  }

  /**
   * A hosted write of a document or a rich text, in one call: the value written is diffed against
   * the field as it stands, compiled and authored as the hosted writer's next group, applied, and
   * the field read back as it now renders, for the copy its row keeps. The cut, the apply and the
   * read share one arena, so the call reads the field's pages once and the pages it wrote.
   */
  async write(request: WriteRequest): Promise<Written> {
    const { value, shape, document, ...at } = request;
    const writer = new Writer(this.ctx, this.#arena);
    const cut = await writer.cut(at, undefined, shape);
    const next = await writer.next(at);
    const group = groupId(next.actor, next.counter);
    const scope = { lineage: next.lineage };
    const editor = new Editor(at.kind, {
      open: () => Promise.resolve({ group, scope }),
      read: () =>
        Promise.reject(
          hostedError("EMBEDDED_INVARIANT", "A write's cut answers its diff's reads."),
        ),
    });
    const nested = new Nested(editor, Structure.decode(cut.structure, scope));
    try {
      await (document === undefined
        ? nested.text(cut.value, value)
        : nested.write(document, cut.value, value));
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      throw error;
    }
    if (editor.empty) return {};
    const { update } = await this.edit({
      ...at,
      plan: editor.plan().slice().buffer,
      group: group.slice().buffer,
    });
    const [read] = await new Materialize(this.ctx, this.#arena).read([
      {
        ...at,
        fields: [at.field],
        ...(shape === undefined ? {} : { shapes: { [at.field]: shape } }),
      },
    ]);
    return { update, value: record(read?.values)?.[at.field] };
  }

  /**
   * Apply what this commit placed on each field to its arena, once per field: a commit carrying
   * many groups of one field applies them together.
   */
  async #apply(): Promise<void> {
    for (const { field, bytes, frames, placed } of this.#pending.values())
      await this.#fields.apply(field, bytes, frames, placed, this.#tallies.get(field._id));
    this.#pending.clear();
    this.#tallies.clear();
  }

  #bounds(request: Request): void {
    if (request.kind !== "apply") return;
    if (request.merge.length > MAX_SOURCE_EFFECTS)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "Embedded commit carries too many merge effects.",
      );
    const addresses = new Addresses();
    const targets = new Set<number>();
    let previous = -1;
    for (const insert of request.settlement.inserts) {
      // The device inserts the run made a row for: a subset of its ordinals, ascending.
      if (!Number.isInteger(insert.ordinal) || insert.ordinal <= previous) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge settlement insert ordinals must ascend.",
        );
      }
      previous = insert.ordinal;
      const target = addresses.get(insert.table, insert.id);
      if (targets.has(target))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge settlement inserts must identify unique rows.",
        );
      targets.add(target);
    }
    const ids = new Set<string>();
    for (const effect of request.merge) {
      const id = unbuffer(effect.effectId);
      if (ids.has(id))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "Embedded commit carries a duplicate merge effect ID.",
        );
      ids.add(id);
    }
  }

  #reused(priorOutcome: Settlement["outcome"]): never {
    throw new ConvexError({
      code: "EMBEDDED_MUTATION_ID_REUSE",
      message: "Mutation ID was reused for a different logical mutation or replay attempt.",
      priorOutcome,
    });
  }

  /**
   * A replay of an applied mutation answers with the settlement it already has; the replicated
   * mutation re-addresses its effects to the rows the replay names.
   */
  #duplicate(settlement: Settlement): never {
    throw new ConvexError({
      code: "EMBEDDED_DUPLICATE",
      message: "Mutation was already applied.",
      settlement,
    });
  }

  /**
   * Refuse a commit whose witnesses no longer hold: a field advanced past what the replica read
   * by an actor another replica (or the deployment) authors as, or appeared where the replica saw
   * none. The replica's own groups past its read were in the field its handler read.
   */
  async #witness(owner: string, witnesses: Witnesses, targets: readonly Target[]): Promise<void> {
    if (witnesses.length > MAX_MERGE_WITNESSES) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Embedded commit accepts at most ${MAX_MERGE_WITNESSES} merge witnesses; this mutation read ${witnesses.length} collaborative fields, so read fewer per mutation or split it.`,
      );
    }
    const addresses = new Addresses();
    const seen = new Set<number>();
    let stale = false;
    for (const witness of witnesses) {
      const key = addresses.get(witness.table, witness.rowId, witness.field);
      if (seen.has(key))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "Embedded commit carries a duplicate merge witness.",
        );
      seen.add(key);
      const current = await this.#fields.read(witness);
      const active = current && !current.detached ? current : null;
      const holds = active ? await this.#holds(active, witness.cursor, owner) : witness.genesis;
      stale ||= !holds;
    }
    if (stale) {
      throw new ConvexError({
        code: "EMBEDDED_REBASE",
        message: "An authoritative merge dependency advanced after the local mutation ran.",
        targets: targets.map(({ table, rowId }) => ({ table, rowId })),
      });
    }
  }

  async #holds(field: Field, cursor: bigint | undefined, owner: string): Promise<boolean> {
    return await this.#effects.unmoved(field, cursor, owner);
  }

  async #write(
    effect: MergeEffect,
    frames: readonly Frame[] | Refusal,
    ordinal: number,
    settlement: Request["settlement"] | undefined,
    targets: readonly Target[],
    found: Field | null,
    following: Following,
    owner: string | undefined,
  ): Promise<Field> {
    // Empty bytes are an update with no frame: `truncated`, as every other ingest path answers.
    if (effect.payload.byteLength === 0) throw inadmissible("truncated");
    if (effect.payload.byteLength > MAX_MERGE_PAYLOAD_BYTES) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `merge payload must contain 1-${MAX_MERGE_PAYLOAD_BYTES} bytes.`,
      );
    }
    if (effect.effectId.byteLength !== EFFECT_ID_BYTES) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `merge effect ID must be ${EFFECT_ID_BYTES} bytes.`,
      );
    }
    const { intent } = effect;
    const actor = actorOf(frames);
    // A payload with no group names no author: an initializer's is not its seed, and an
    // update's is refused by the law its bytes break.
    if (actor === undefined || frames instanceof Refusal) {
      if (intent.op === "initialize") throw inadmissible("intentMismatch");
      if (!(frames instanceof Refusal)) throw inadmissible("emptyGroup");
      const code = ADMISSION_CODES.find((known) => known === frames.code);
      if (code === undefined) throw frames;
      throw inadmissible(code);
    }
    if (intent.op === "initialize" && actor !== SEED_ACTOR) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge initialization must use the reserved seed actor.",
      );
    }
    // `kind` comes from the schema-bound push artifact whose runtime digest this protocol
    // verified; the first effect fixes it on the field row and later effects may not change it.
    if (found && found.kind !== effect.kind) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge field kind or storage does not match the active field.",
      );
    }
    // A deleted row's field is detached: its root is no longer live, so an append is refused in
    // the one refusal vocabulary rather than failing untyped, and its history stays as it was.
    if (found?.detached) throw inadmissible("targetNotLive");
    const field = found ?? (await this.#fields.create(effect, effect.kind));
    // The lineage, the prior effect, and the placement are independent reads of one field. A
    // replayed effect is settled from `prior` alone: its placement against a clock that already
    // holds it is not consulted, so that outcome is held, not thrown.
    const lineage = this.#fields.lineage(effect, settlement);
    const [, prior, placement] = await Promise.all([
      lineage,
      this.#effects.read(field, effect.effectId),
      this.#place(field, effect, actor, frames, lineage, targets, following).then(
        (groups) => ({ groups }),
        (error: unknown) => ({ error }),
      ),
    ]);
    if (actor !== SEED_ACTOR) {
      const refusal = await this.#effects.claim(field, actor, owner);
      if (refusal !== undefined) throw inadmissible(refusal);
    }
    if (prior) {
      if (!Effects.same(prior, effect, actor)) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge effect ID was reused with different causal bytes.",
        );
      }
      return field;
    }
    if (!("groups" in placement)) throw placement.error;
    const placed = new Set(placement.groups.map(({ groupId }) => groupId));
    const pending = this.#pending.get(field._id) ?? {
      field,
      bytes: 0,
      frames: [],
      placed: [],
    };
    pending.bytes += effect.payload.byteLength;
    if (Array.isArray(frames))
      pending.frames.push(...frames.filter(({ group }) => placed.has(group.id)));
    pending.placed.push(...placement.groups);
    // Tallies bound the projection from above; only a field they cannot clear is measured
    // exactly, with every group this commit places on it before this one.
    const tallies = this.#tallies.get(field._id) ?? new Tallies(this.ctx, field);
    this.#tallies.set(field._id, tallies);
    if (!(await tallies.within(pending.frames))) {
      const value = await new Materialize(this.ctx, this.#arena).placed(
        field,
        pending.frames,
        pending.placed,
      );
      if (!fits(value)) throw inadmissible("limitExceeded");
    }
    this.#pending.set(field._id, pending);
    await this.#effects.write(field, effect, actor, ordinal, placement.groups, owner);
    return field;
  }

  /**
   * Place an effect's groups on the field's clock. An initializer is re-derived from the value its
   * row was inserted with. An authored update is judged by the field's admission against the rows
   * it names.
   */
  async #place(
    field: Field,
    effect: MergeEffect,
    actor: string,
    frames: readonly Frame[],
    lineage: Promise<string>,
    targets: readonly Target[],
    following: Following,
  ): Promise<readonly Placed[]> {
    if (effect.intent.op !== "merge") {
      // An initializer stands only on an empty field, which one row answers.
      if (await this.#fields.occupied(field)) throw inadmissible("intentMismatch");
      const engine = new FieldEngine(unbinary(await lineage));
      const verdict = await engine.verify(
        { kind: effect.kind, actorId: actor, intent: effect.intent },
        effect.payload,
      );
      if (verdict === "refused") throw inadmissible("intentMismatch");
      if (verdict === "deferred") throw this.#deferred(targets);
      const placed = engine.placed();
      if (placed === undefined) {
        throw hostedError(
          "EMBEDDED_INVARIANT",
          "merge initializer was admitted without a placement.",
        );
      }
      return [placed];
    }
    if (actor === SEED_ACTOR) throw inadmissible("actorMismatch");
    if (frames.some((frame) => frame.group.actorId !== actor)) {
      throw inadmissible("actorMismatch");
    }
    return await this.#admit(field, effect.kind, frames, await lineage, targets, following);
  }

  async #admit(
    field: Field,
    kind: MergeEffect["kind"],
    frames: readonly Frame[],
    lineage: string,
    targets: readonly Target[],
    following: Following,
  ): Promise<readonly Placed[]> {
    // An update is judged from the group rows it names and never reads history: every placed
    // group's row carries what admission reads of it.
    const admitted = await this.#quick(field, kind, frames, lineage, following);
    if ("unknown" in admitted)
      throw hostedError("EMBEDDED_INVARIANT", "A placed group's row cannot answer admission.");
    if ("deferred" in admitted) throw this.#deferred(targets);
    if ("refused" in admitted) throw inadmissible(admitted.refused);
    return admitted.placed;
  }

  /**
   * An update judged from the rows it names, with the stored context branches judging opens
   * loaded as it opens them.
   */
  async #quick(
    field: Field,
    kind: MergeEffect["kind"],
    frames: readonly Frame[],
    lineage: string,
    following: Following,
  ) {
    const rows = await Rows.open(this.ctx, field, lineage, frames);
    return await rows.nodes.run(() => new Admission(rows, rootKind(kind)).judge(frames, following));
  }

  #deferred(targets: readonly Target[]): ConvexError<Value> {
    // The group stands on an earlier push of its own author that this deployment has not applied.
    // That push is retained at the replica's queue front, so this one is retried behind it.
    return new ConvexError({
      code: "EMBEDDED_REBASE",
      message: "A merge group stands on causal history the deployment has not applied yet.",
      targets: targets.map(({ table, rowId }) => ({ table, rowId })),
    });
  }
}
