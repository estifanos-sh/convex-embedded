import { asObjectValidator } from "convex/values";
import type { GenericValidator, PropertyValidators, ValidatorJSON, Value } from "convex/values";
import type {
  FunctionVisibility,
  GenericDocument,
  GenericDataModel,
  GenericMutationCtx,
  MutationBuilder,
  RegisteredMutation,
} from "convex/server";

import { Meter } from "../component/meter";
import { Cuts, type Cut } from "../component/sequenced/cut";
import { Domain } from "../lib/domain";
import { EmbeddedDefinitionError, errorMessage, hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import { type HostedIds, validateJson } from "../client/validate";
import { fieldValue } from "../schema/field";
import type { Handles } from "../component/handles";
import type { Capture, Render } from "./capture";
import type { Installation } from "./installation";
import type { MutationCtx } from "./replicated";
import { Run } from "./run";
import { Declared } from "./declared";
import { Schema } from "../sequence/schema";
import { Folds } from "./folds";
import { EMBEDDED } from "../schema/table";
import { entryOf, Settles, shows, valueOf, type Wake } from "./settles";
import { HeldKind } from "./held";
import { Remint } from "./remint";
import { Transport } from "./transport";
import { type Entry, Writes } from "./writes";
import type { Write } from "../../../../docs/spec/fields/hosted.yaml";
import type { Hosted, Removed, Written } from "../../../../docs/spec/fields/log.yaml";
import type { Added } from "../../../../docs/spec/sync/keys.yaml";
import type { Hosted as HostedReset, Minted } from "../../../../docs/spec/sync/reset.md";

/**
 * A replicated mutation as its builder's implementation receives it: the typed overload has
 * already checked the handler against the definition's validators, so only its presence matters.
 */
export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;
type Ctx = GenericMutationCtx<GenericDataModel>;

/**
 * Registers one replicated mutation: the application's function, a hosted run with exactly the
 * arguments and return value it declared. It carries its `Mutation`, from which the generated
 * transport module registers the internal mutation that runs the same handler for a device's
 * record or a nested call inside another replicated mutation's run (`Transports`).
 */
export function replicatedMutation<Visibility extends FunctionVisibility, Definition>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: MutationDefinition<Definition>,
): RegisteredMutation<Visibility, never, unknown> {
  // The overload typed the handler's context by the application's data model; the projected
  // context built here is dynamic, so the handler takes it as the generic one.
  const handler = definition.handler as MutationHandler;
  const args = asObjectValidator(definition.args ?? {});
  if (args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded mutation arguments must be an object validator.");
  }
  if (Object.hasOwn(args.fields, Transport.FIELD)) {
    throw new EmbeddedDefinitionError(`Embedded mutation argument ${Transport.FIELD} is reserved.`);
  }
  const declared = new Declared(args.fields, definition.returns ?? undefined);
  const run = new Mutation(installation, handler, declared);
  const registered = base({
    get args() {
      return declared.redacted;
    },
    get returns() {
      return declared.returned;
    },
    handler: (ctx: Ctx, authored: Record<string, unknown>) => {
      declared.sealed.ensure(authored);
      return run.hosted(Meter.guard(ctx, installation.loads), authored);
    },
  });
  const described = Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: run,
  });
  return Object.defineProperty(described, "__embeddedDeclared", { get: () => declared.kinds });
}

/** {@link Write}, {@link Written} */
export class Mutation {
  constructor(
    readonly installation: Installation,
    readonly handler: MutationHandler,
    readonly declaration: Declared,
  ) {}

  /** The arguments' validator as Convex registers them. */
  get args(): ValidatorJSON {
    return this.declaration.args;
  }

  /** Each argument declared a collaborative whole value (`e.text()`, `e.rich()`), by its kind:
   * the argument a record's held field names is one of these. */
  get declared(): Readonly<Record<string, string>> {
    return this.declaration.kinds;
  }

  /** {@link Added}: the deployment's own run never decides membership. */
  async hosted(ctx: Ctx, authored: Record<string, unknown>): Promise<unknown> {
    const { result, capture } = await this.run(ctx, authored);
    if (capture.touches(this.installation.memberships))
      throw hostedError(
        "EMBEDDED_PENDING",
        "a membership is inserted, deleted or moved only by a member's device, which signs its keyring",
      );
    return result;
  }

  async run(
    ctx: Ctx,
    authored: Record<string, unknown>,
  ): Promise<{ result: unknown; capture: Capture }> {
    const { component } = this.installation;
    const run = new Run(ctx, this.installation, undefined);
    try {
      const result = await run.handle(this.handler, authored);
      await run.settle();
      const author = new Writes(run.capture, this.installation);
      const writes = await author.entries();
      await run.close();
      const bump = run.capture.fenced();
      const logged = writes.filter(
        ({ inserted, kind, value }) =>
          HeldKind.decode(kind) === undefined &&
          (!inserted || (kind !== undefined && Schema.unnamed(kind, value))),
      );
      const handles =
        writes.length === 0 && bump.length === 0 ? undefined : await Settles.handles();
      const rooms = [...run.capture.cells].flatMap(([key, cells]) => {
        const [table = "", rowId = ""] = key.split("\u0000");
        if (!this.installation.roomed(table) || cells.size === 0) return [];
        const room = this.installation.room(table, rowId, run.capture.left(table, rowId));
        return [{ table, rowId, ...(typeof room === "string" ? { room } : {}), cells: [...cells] }];
      });
      const renders = await this.hold(ctx, run.capture, writes, handles);
      if (logged.length > 0 || bump.length > 0)
        Meter.held(
          await ctx.meta.getTransactionMetrics(),
          Meter.plus(
            this.installation.loads.of(component.fields.hosted),
            Meter.plus(Meter.fences(bump.length), Meter.times(Meter.UNFENCED, bump.length)),
          ),
        );
      const appended =
        logged.length === 0 && bump.length === 0 && rooms.length === 0
          ? { logged: [], named: [], woken: [] }
          : await ctx.runMutation(component.fields.hosted, {
              writes: await Promise.all(logged.map(async (write) => await author.hosting(write))),
              bump,
              ...(handles === undefined ? {} : { handles }),
              ...(rooms.length === 0 ? {} : { rooms }),
            });
      const held = appended === "reminting" ? null : appended;
      if (held !== null) run.capture.lineages.hand(held.named, []);
      const logs = new Map((held?.logged ?? []).map((entry) => [entry.field, entry]));
      const woken = new Set(held?.woken);
      const stamped: { log: string; digest: string; raises: boolean }[] = [];
      const rows = new Map<string, { table: string; rowId: string }>();
      for (const { table, rowId, field, ref, value, inserted, kind } of logged) {
        const log = logs.get(ref);
        const row = inserted ? {} : await run.capture.base(table, rowId);
        const stored =
          appended === "reminting" && value !== undefined && kind !== undefined
            ? Remint.bare(kind, value)
            : log === undefined || row === null
              ? value
              : await this.rendered(run.capture, row, table, field, log.cuts);
        renders.push({ table, rowId, field, value: stored });
        const digest = hashValue(Domain.PLAIN, stored ?? null);
        if (log !== undefined && digest !== log.digest)
          stamped.push({ log: log.log, digest, raises: false });
        if (woken.has(ref)) rows.set(`${table}\u0000${rowId}`, { table, rowId });
      }
      for (const { table, rowId } of rows.values())
        await new Settles(ctx.scheduler).logged(table, rowId);
      await run.capture.render(renders);
      await run.capture.unseat();
      if (stamped.length > 0) await ctx.runMutation(component.fields.rendered, { writes: stamped });
      return { result, capture: run.capture };
    } catch (error) {
      // A run past a Convex limit is refused typed, naming the limit, as a device's is.
      throw (await new Meter(ctx).refuse(error)) ?? error;
    }
  }

  /**
   * {@link Write}: each held field of `writes` the run did not insert, written whole at head under
   * the hosted writer in the run's transaction and folded there by the field's fold, which starts a
   * field not started ({@link Hosted}), whose value and version entry it answers to render now; its
   * row's settle woken where that fold does not take it and the log does. A removal's write is
   * diffed from what the row held before the run took its key, and its fold renders only where a
   * row beside it left a value ({@link Removed}). While a reset runs the row takes what the run
   * wrote, and the field reads it once the reset ends ({@link HostedReset}), its items minted as the
   * reset mints the rows once the state is cleared ({@link Minted}).
   */
  async hold(
    ctx: Ctx,
    capture: Capture,
    writes: readonly Entry[],
    handles?: Handles,
    seq?: number,
  ): Promise<Render[]> {
    const { component } = this.installation;
    const renders: Render[] = [];
    const entries = new Map<string, { table: string; rowId: string; value: object }>();
    const wakes = new Map<string, Wake>();
    for (const { table, rowId, field, ref, value, inserted, kind: declared } of writes) {
      const kind = HeldKind.decode(declared);
      if (inserted || kind === undefined) continue;
      const row = await capture.found(table, rowId);
      const entry = entryOf(row, field);
      const written = value ?? Schema.empty(kind) ?? null;
      const seen = capture.views?.seen(ref);
      const hosted = await ctx.runMutation(component.chunks.hosted, {
        field: ref,
        table,
        rowId,
        name: field,
        kind,
        value: valueOf(row, field, kind),
        rest: Folds.rest(row, field),
        ...(entry === undefined ? {} : { entry }),
        written,
        ...(seen === undefined ? {} : { seen }),
        ...(seq === undefined ? {} : { seq }),
        ...(handles === undefined ? {} : { handles }),
      });
      const key = `${table}\u0000${rowId}`;
      if (hosted === "resetting") renders.push({ table, rowId, field, value });
      else if (typeof hosted === "object" && "reminting" in hosted)
        renders.push({
          table,
          rowId,
          field,
          value: value === undefined ? value : Remint.value(kind, value, hosted.reminting),
        });
      else if (typeof hosted === "object") {
        const { folded } = hosted;
        if (folded.kind !== "folded" || !folded.shown) continue;
        if (
          folded.value !== undefined &&
          (value !== undefined ||
            shows(await capture.known(table, rowId), field, kind, folded.value))
        )
          renders.push({ table, rowId, field, value: folded.value });
        const stored: unknown = row?.[EMBEDDED];
        const held = entries.get(key) ?? {
          table,
          rowId,
          value: typeof stored === "object" && stored !== null ? stored : {},
        };
        held.value = { ...held.value, [field]: folded.version };
        entries.set(key, held);
      } else if (hosted !== "unchanged") {
        wakes.set(key, { table, rowId });
      }
    }
    for (const { table, rowId, value } of entries.values())
      renders.push({ table, rowId, field: EMBEDDED, value });
    await new Settles(ctx.scheduler).rows([...wakes.values()]);
    return renders;
  }

  refusal(value: unknown, ids: HostedIds): string | undefined {
    const { returns } = this.declaration;
    if (returns === undefined) return undefined;
    try {
      validateJson(value, returns, "return value", ids);
      return undefined;
    } catch (error) {
      return errorMessage(error);
    }
  }

  async rendered(
    capture: Capture,
    row: GenericDocument,
    table: string,
    field: string,
    cuts: readonly Cut[],
  ): Promise<Value | undefined> {
    const moved = Cuts.apply(fieldValue(row, field), cuts);
    return moved === undefined ? undefined : await capture.lineages.hosted(table, field, moved);
  }
}
