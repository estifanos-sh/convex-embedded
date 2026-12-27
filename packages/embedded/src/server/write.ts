import {
  type FunctionVisibility,
  type GenericDataModel,
  type GenericMutationCtx,
  getFunctionName,
  internalMutationGeneric,
  type MutationBuilder,
  mutationGeneric,
  type RegisteredMutation,
} from "convex/server";
import { asObjectValidator, ConvexError, type Infer, v } from "convex/values";
import type {
  GenericValidator,
  PropertyValidators,
  ValidatorJSON,
  Value as ConvexValue,
} from "convex/values";

import { validateJson, worded } from "../client/validate";
import { Value } from "../client/value";
import { digest, type Version } from "../component/chunked/version";
import { Loaded } from "../component/loaded";
import { Meter } from "../component/meter";
import { reach } from "../contract/reach";
import { Rows as Dropped } from "../component/sequenced/dropped";
import {
  EmbeddedDefinitionError,
  EmbeddedInvalidArgumentError,
  hostedError,
  mistaken,
  uncaught,
} from "../lib/error";
import { Limit } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { record } from "../lib/record";
import { DocumentSize } from "../lib/size";
import { Rows } from "../lib/rows";
import { wroteValidator, writeValidator, type Write as Sent, type Wrote } from "../lib/write";
import { sealedAudiences } from "../schema/meta";
import { emptyValue } from "../sequence/schema";
import { equalValues } from "../sequence/values";
import { type ForwardAsk, type Kept, keptCrossing } from "./batch";
import { Clones } from "./clones";
import { callable, Declared } from "./declared";
import { HeldKind } from "./held";
import { applicationName, componentPath, installedPath } from "./hosted";
import type { Installation } from "./installation";
import { Nest } from "./nest";
import { Opens } from "./opens";
import { Paged } from "./paged";
import { Principal } from "./principal";
import { Pushed } from "./pushed";
import { ensureReplicated, mutationCall, queryCall, replicatedRunQuery } from "./query";
import type { Deferral } from "./audiences";
import { type NestedWrite, nestedWriteValidator, type Ran, PagedRan } from "./ran";
import { Remint } from "./remint";
import { Replay } from "./replay";
import type { MutationCtx } from "./replicated";
import { RevisionCapture } from "./revision";
import { Scheduled } from "./scheduled";
import { Settles } from "./settles";
import { Transport } from "./transport";
import { Turn } from "./turn";
import { Uploaded } from "./uploaded";
import { Writer } from "./writer";
import type { Faithful, Hosted, Issued } from "../../../../docs/spec/fields/log.yaml";
import type { Write as WriteLaw } from "../../../../docs/spec/fields/hosted.yaml";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Internal } from "../../../../docs/spec/runtime/meta.yaml";
import type { Guarded } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Nested, Serial } from "../../../../docs/spec/mutations/nested.yaml";
import type { RefusalCodes } from "../../../../docs/spec/queries/watches.yaml";

export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

/** docs/spec/storage/outbox.md, Twice; a forwarded call, as `push.ts` hands it over. */
const forwardedCallValidator = () =>
  v.object({
    token: v.string(),
    crossed: v.boolean(),
    replicaId: v.string(),
    mutationId: v.string(),
    next: v.optional(v.number()),
    epoch: v.optional(v.union(v.string(), v.null())),
  });
type ForwardedCall = Infer<ReturnType<typeof forwardedCallValidator>>;
type Forward = Omit<ForwardAsk, "epoch"> & { epoch?: string };

/** {@link Issued} */
interface Rendered {
  readonly values: Map<string, ConvexValue | undefined>;
  readonly versions: Record<string, Version>;
}

type MutationHandler = (ctx: MutationCtx, args: unknown) => unknown;
type Ctx = GenericMutationCtx<GenericDataModel>;

export function replicatedMutation<Visibility extends FunctionVisibility, Definition>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: MutationDefinition<Definition>,
): RegisteredMutation<Visibility, never, unknown> {
  const handler: MutationHandler = callable(definition.handler);
  const args = definition.args ? asObjectValidator(definition.args) : undefined;
  if (args !== undefined && args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded mutation arguments must be an object validator.");
  }
  const declared = new Declared(args?.fields, definition.returns ?? undefined);
  const write = new Write(installation, handler, declared);
  const registered = base({
    get args() {
      if (args !== undefined) sealedAudiences(args.fields, installation.audienced);
      return declared.redacted;
    },
    get returns() {
      return declared.returned;
    },
    handler: async (ctx: Ctx, authored: unknown) =>
      await write.hosted(write.guarded(ctx), authored),
  });
  const described = Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: write,
  });
  return Object.defineProperties(described, {
    __embeddedDeclared: { get: () => declared.kinds },
    __embeddedAudiences: { get: () => declared.sealed.audiences },
  });
}

/** {@link WriteLaw}, {@link Faithful} */
export class Write {
  constructor(
    readonly installation: Installation,
    readonly handler: MutationHandler,
    readonly declaration: Declared,
  ) {}

  get args(): ValidatorJSON {
    return this.declaration.args;
  }

  get declared(): Readonly<Record<string, string>> {
    return this.declaration.kinds;
  }

  /** {@link Guarded} */
  guarded(ctx: Ctx, mask?: string): Ctx {
    const state =
      mask === undefined ? ({ kind: "unstarted" } as const) : { kind: "handed" as const, mask };
    return Meter.guard(ctx, new Loaded(ctx.meta, this.installation.loads, state));
  }

  /** docs/spec/sync/push.yaml, Batch */
  push(spelled: string): RegisteredMutation<"public", Record<string, unknown>, Promise<Wrote>> {
    return mutationGeneric({
      get args() {
        return { [Transport.WRITE]: writeValidator(), [Transport.ARGS]: v.any() };
      },
      get returns() {
        return wroteValidator();
      },
      handler: async (
        ctx: Ctx,
        {
          [Transport.WRITE]: sent,
          [Transport.ARGS]: authored,
        }: { [Transport.WRITE]: Sent; [Transport.ARGS]: unknown },
      ) =>
        await new Replay(this, this.guarded(Transport.ctx(ctx, "public", spelled)), sent).run(
          authored,
        ),
    });
  }

  /** {@link Hosted}, {@link Rooted} */
  async hosted(ctx: Ctx, authored: unknown): Promise<unknown> {
    const writer = new Writer(ctx, this.installation);
    try {
      const result = await this.#unsealed(ctx, writer, authored);
      await this.#cross(ctx, writer, await writer.settled());
      await writer.flushed();
      return result;
    } catch (error) {
      const rooted = await this.rooted(ctx, writer);
      if (rooted !== undefined) throw rooted;
      /** {@link RefusalCodes} */
      throw (await new Meter(ctx).refuse(error)) ?? error;
    }
  }

  /** {@link Nested} */
  transport(
    visibility: FunctionVisibility,
  ): RegisteredMutation<"internal", Record<string, unknown>, unknown> {
    return internalMutationGeneric({
      get args() {
        return {
          [Transport.ARGS]: v.any(),
          [Transport.FIELD]: v.union(
            nestedWriteValidator(),
            v.object({ forward: forwardedCallValidator() }),
          ),
        };
      },
      handler: async (
        ctx: Ctx,
        {
          [Transport.ARGS]: authored,
          [Transport.FIELD]: at,
        }: {
          [Transport.ARGS]: unknown;
          [Transport.FIELD]: NestedWrite | { forward: ForwardedCall };
        },
      ): Promise<unknown> => {
        const run = this.guarded(
          Transport.ctx(ctx, visibility),
          "forward" in at ? undefined : at.loaded,
        );
        return "forward" in at
          ? await this.#forwarded(run, authored, at.forward)
          : await this.#nested(run, authored, at);
      },
    });
  }

  /** {@link Nested} */
  async #nested(ctx: Ctx, authored: unknown, { places, run }: NestedWrite) {
    const pushed = run === undefined ? undefined : new Pushed(ctx, run);
    const writer = new Writer(
      ctx,
      this.installation,
      pushed?.recorded,
      new Map(places.map(({ table, count }) => [table, count])),
    );
    const args = this.declaration.argued(authored);
    validateJson(args, this.args, worded.argument, writer);
    const served = run?.carried === true ? Pushed.carried(ctx) : ctx;
    const value = (await this.#unsealed(served, writer, args, pushed)) ?? null;
    const { returns } = this.declaration;
    /** docs/spec/mutations/nested.yaml, Rollback */
    let unreturned: string | undefined;
    try {
      if (returns !== undefined) validateJson(value, returns, worded.returned, writer);
    } catch (error) {
      if (!(error instanceof EmbeddedInvalidArgumentError)) throw error;
      unreturned = error.message;
    }
    writer.effects.files.push(...(pushed?.stored.claims ?? []));
    const ran = await writer.settled();
    await writer.flushed();
    /** {@link Guarded} */
    const loaded = (await Loaded.decode(ctx)?.delta()) ?? "";
    return {
      value,
      ...(loaded === "" ? {} : { loaded }),
      ran: PagedRan.encode(pushed === undefined ? { ...ran, touched: [] } : ran),
      typed: Paged.encode(writer.typed()),
      ...(pushed === undefined ? {} : { stored: pushed.stored.count, taken: pushed.taken }),
      ...(writer.oversized === undefined ? {} : { oversized: writer.oversized }),
      ...(unreturned === undefined ? {} : { unreturned }),
    };
  }

  /** docs/spec/storage/outbox.md, Twice; {@link WriteLaw}, {@link Internal} */
  async #forwarded(
    ctx: Ctx,
    authored: unknown,
    { token, crossed, epoch, ...forward }: ForwardedCall,
  ): Promise<{ value: unknown }> {
    const { name, visibility } = await ctx.meta.getFunctionMetadata();
    if (visibility === "internal")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", reach("absent", name));
    const writer = new Writer(ctx, this.installation);
    try {
      validateJson(this.declaration.argued(authored), this.args, worded.argument, writer);
      const value = (await this.#unsealed(ctx, writer, authored)) ?? null;
      const { returns } = this.declaration;
      if (returns !== undefined) validateJson(value, returns, worded.returned, writer);
      const ran = await writer.settled();
      if (crossed) this.restarted(writer, authored);
      const kept = await this.#cross(ctx, writer, ran, {
        ...forward,
        ...(typeof epoch === "string" ? { epoch } : {}),
        outcome: { value },
      });
      if (kept !== undefined) throw Nest.part(token, keptCrossing.encode(kept));
      await writer.flushed();
      return { value };
    } catch (error) {
      throw (await this.rooted(ctx, writer)) ?? error;
    }
  }

  /** docs/spec/fields/base.yaml, Declared, Restart */
  restarted(writer: Writer, authored: unknown): void {
    const sent = new Map(
      Object.entries(record(authored) ?? {}).map(([name, value]) => [name, digest(value)]),
    );
    const every = new Set(sent.values());
    const declared = [...sent].filter(([name]) => Object.hasOwn(this.declaration.kinds, name));
    const texts = new Set(declared.map(([, value]) => value));
    for (const { table, field, digest: written } of writer.typed()) {
      const column = this.installation.mergeFields.get(table)?.get(field);
      const whole =
        column?.kind === "text"
          ? texts.has(written) || (column.of === undefined && sent.get(field) === written)
          : every.has(written);
      if (whole)
        throw hostedError(
          "EMBEDDED_REJECTED",
          `${table}.${field} was written from a state its device no longer holds.`,
        );
    }
  }

  async #unsealed(ctx: Ctx, writer: Writer, authored: unknown, pushed?: Pushed): Promise<unknown> {
    const opens = new Opens();
    const result = await this.handle(ctx, writer, authored, { opens, pushed });
    opens.unsealed();
    return result;
  }

  /** {@link Rooted} */
  async handle(
    ctx: Ctx,
    writer: Writer,
    authored: unknown,
    { opens, pushed }: { readonly opens: Opens; readonly pushed?: Pushed | undefined },
  ): Promise<unknown> {
    await this.declaration.sealed.ensure(writer, authored);
    const { bound } = await writer.ids.bind({ bound: Value.clone(authored) });
    opens.argue(this.declaration.sealed.envelopes(bound));
    const revisions = new RevisionCapture(writer, ctx, this.installation, pushed ?? null);
    const turn = new Turn();
    const context = this.#context(ctx, writer, { opens, revisions, pushed, turn });
    const clones = writer.watching ? new Clones() : undefined;
    const run = () => this.handler(context, bound);
    clones?.open();
    let result: unknown;
    try {
      result = await (pushed?.evaluation.run(run) ?? run());
    } catch (error) {
      throw uncaught(error);
    } finally {
      /** {@link Serial} */
      await turn.settle();
      clones?.close();
    }
    writer.effects.revisions.push(...revisions.named());
    /** docs/spec/fields/disclosure.yaml, Returned */
    return Value.clone(result);
  }

  #context(
    ctx: Ctx,
    writer: Writer,
    {
      opens,
      revisions,
      pushed,
      turn,
    }: {
      readonly opens: Opens;
      readonly revisions: RevisionCapture;
      readonly pushed: Pushed | undefined;
      readonly turn: Turn;
    },
  ): MutationCtx {
    const { installation } = this;
    const run: Parameters<typeof replicatedRunQuery>[2] = (reference, args, options) =>
      ctx.runQuery(reference, args, options);
    const queries = replicatedRunQuery(
      installation,
      writer.ids,
      run,
      /** docs/spec/runtime/globals.yaml, Drawn */
      pushed === undefined
        ? run
        : (reference, args, options, drawn) =>
            new Nest(ctx, writer.watch).query(reference, args, options, drawn),
    );
    return {
      ...ctx,
      db: turn.through(writer),
      meta: {
        ...ctx.meta,
        getTransactionMetrics: () => turn.act(() => ctx.meta.getTransactionMetrics()),
      },
      runQuery: queryCall("mutation", pushed?.evaluation, (reference, args, options, drawn) =>
        turn.queue(async () => {
          if (installedPath(reference) !== undefined)
            return await ctx.runQuery(reference, args, options);
          await writer.flushed();
          return await queries(reference, args, options, drawn);
        }),
      ),
      runMutation: mutationCall((reference, args, options) => {
        /** docs/spec/mutations/nested.yaml, Random */
        const seed =
          applicationName(reference) === undefined ? undefined : pushed?.evaluation.stream.word();
        return turn.queue(async () => {
          const path = componentPath(reference);
          if (path !== undefined) return await revisions.call(path, reference, args);
          if (installedPath(reference) !== undefined)
            return await ctx.runMutation(reference, args, options);
          ensureReplicated(installation.manifest, reference, "mutation");
          const name = getFunctionName(reference);
          const nested = seed === undefined ? undefined : pushed?.nested(name, seed);
          await writer.flushed();
          const places = [...writer.places].map(([table, count]) => ({ table, count }));
          const target = new Transport(name).reference<"mutation">();
          /** {@link Guarded} */
          const modules = Loaded.decode(ctx);
          const mask = await modules?.mask();
          const carried = {
            [Transport.ARGS]: args,
            [Transport.FIELD]: {
              places,
              ...(nested === undefined ? {} : { run: nested }),
              ...(mask === undefined ? {} : { loaded: mask }),
            },
          };
          /** docs/spec/runtime/limits/transactions.yaml, Carried */
          if (nested !== undefined) {
            const size = DocumentSize.value([carried]);
            const limit = LIMITS.functionArgumentBytes;
            if (size > limit && DocumentSize.value([args]) <= limit)
              writer.oversized ??= Limit.arguments(name, size);
          }
          const { value, ran, typed, stored, taken, oversized, unreturned, loaded } =
            await ctx.runMutation(target, carried, options);
          await modules?.learned(loaded ?? "");
          writer.oversized ??= oversized;
          await writer.absorb(PagedRan.decode(ran), Paged.decode(typed));
          if (stored !== undefined) pushed?.absorb({ stored, taken: taken ?? [] });
          if (unreturned !== undefined) throw mistaken(unreturned);
          return value;
        });
      }),
      scheduler: turn.through(
        new Scheduled(ctx.scheduler, writer.effects),
        new Set(["runAfter", "runAt", "cancel"]),
      ),
      storage: turn.through(
        new Uploaded(ctx, installation.component, writer.effects, pushed?.stored),
        new Set(["generateUploadUrl", "store", "delete"]),
      ),
      open: opens.open.bind(opens),
    };
  }

  /** {@link Rooted}, {@link Guarded} */
  async rooted(ctx: Ctx, writer: Writer): Promise<Error | undefined> {
    const audiences = writer.audiences.cross().audiences.map(({ root }) => root);
    if (audiences.length === 0) return;
    try {
      const answered = await ctx.runMutation(this.installation.component.writes.cross, {
        audiences,
        held: [],
      });
      return answered.kind === "refused" ? Write.#refused(audiences, answered.at) : undefined;
    } catch (error) {
      if (error instanceof ConvexError && record(error.data)?.refusal === "limitExceeded") return;
      throw error;
    }
  }

  /** {@link Hosted}, {@link Issued} */
  async #cross(ctx: Ctx, writer: Writer, ran: Ran, forwarded?: Forward): Promise<Kept | undefined> {
    const { held, dropped, senders, attached } = ran;
    const audiences = ran.audiences.map(({ root }) => root);
    const written =
      audiences.length + held.length + dropped.length + senders.length + attached.length;
    if (forwarded === undefined && written === 0) return;
    const crossing = {
      ...(forwarded === undefined ? {} : { forwarded }),
      audiences,
      held: Paged.encode(held),
      ...(dropped.length === 0 ? {} : { dropped: Dropped.encode(dropped) }),
      ...(senders.length === 0 ? {} : await Principal.signs(ctx, senders)),
      ...(attached.length === 0 ? {} : { attached }),
    };
    const { cross } = this.installation.component.writes;
    let answered = await ctx.runMutation(cross, crossing);
    /** docs/spec/sync/reset.md, Minted */
    if (answered.kind === "unstamped")
      answered = await ctx.runMutation(cross, {
        ...crossing,
        handles: await new Settles(ctx).handles(),
      });
    if (answered.kind === "unstamped")
      throw hostedError("EMBEDDED_INVARIANT", "a crossing handed its handles answered unstamped");
    if (answered.kind === "refused") throw Write.#refused(audiences, answered.at);
    if (answered.kind === "kept") return answered.kept;
    if (answered.kind === "reset" || answered.kind === "wrote") return;
    const rows = new Rows<Rendered>();
    const at = (table: string, rowId: string): Rendered => {
      const found: Rendered = rows.get(table, rowId) ?? { values: new Map(), versions: {} };
      rows.set(table, rowId, found);
      return found;
    };
    const answers = answered.kind === "owed" ? [] : Paged.decode(answered.held);
    for (const [index, { table, rowId, field, written }] of held.entries()) {
      const kind = HeldKind.decode(this.installation.kinds.get(table)?.get(field));
      if (kind === undefined) continue;
      if (answered.kind === "owed") {
        if (written.kind === "value")
          at(table, rowId).values.set(field, Remint.value(kind, written.value, answered.index));
        continue;
      }
      const hosted = answers[index];
      if (hosted === undefined || hosted === "unchanged") continue;
      const { folded } = hosted;
      if (folded.kind !== "folded" || !folded.entered) continue;
      const row = at(table, rowId);
      row.versions[field] = folded.version;
      const { shown, value } = folded;
      if (!shown || value === undefined) continue;
      const differs =
        written.kind === "value"
          ? !Value.equal(value, written.value)
          : !equalValues(value, emptyValue(kind) ?? null);
      if (differs) row.values.set(field, value);
    }
    for (const [table, rowId, { values, versions }] of rows.entries())
      await writer.entered(table, rowId, values, versions);
    return undefined;
  }

  /** {@link Rooted} */
  static #refused(this: void, audiences: readonly Deferral["root"][], at: number): Error {
    return hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      audiences[at]?.message ?? "a sealed write's audience refuses it",
    );
  }
}
