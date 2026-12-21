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
import { type Cut, applyCuts } from "../component/sequenced/cut";
import { Domain } from "../lib/domain";
import { EmbeddedDefinitionError, errorMessage, hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import { type HostedIds, validateJson } from "../client/validate";
import { fieldValue } from "../schema/field";
import { sealedAudiences } from "../schema/meta";
import type { Handles } from "../component/handles";
import type { HostedRow } from "./batch";
import type { HostedField } from "../component/chunks";
import type { Capture, Render } from "./capture";
import type { Installation } from "./installation";
import type { MutationCtx } from "./replicated";
import { Run } from "./run";
import { Declared } from "./declared";
import { emptyValue, unnamedValue } from "../sequence/schema";
import { Folds } from "./folds";
import { EMBEDDED, Embedded, type Written as Rendered } from "../schema/embedded";
import { entryOf, Settles, shows, valueOf } from "./settles";
import { HeldKind } from "./held";
import { Remint } from "./remint";
import { Transport } from "./transport";
import { type Entry, Writes } from "./writes";
import type { Atomicity, Write } from "../../../../docs/spec/fields/hosted.yaml";
import type { Faithful, Hosted, Removed } from "../../../../docs/spec/fields/log.yaml";
import type { Added } from "../../../../docs/spec/sync/keys.yaml";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";
import type { Hosted as HostedReset, Minted } from "../../../../docs/spec/sync/reset.md";
import type { RefusalCodes } from "../../../../docs/spec/queries/watches.yaml";

export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

type MutationHandler = (ctx: MutationCtx, args: Record<string, unknown>) => unknown;
type Ctx = GenericMutationCtx<GenericDataModel>;

export function replicatedMutation<Visibility extends FunctionVisibility, Definition>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: MutationDefinition<Definition>,
): RegisteredMutation<Visibility, never, unknown> {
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
      sealedAudiences(args.fields, installation.audienced);
      return declared.redacted;
    },
    get returns() {
      return declared.returned;
    },
    handler: async (ctx: Ctx, authored: Record<string, unknown>) =>
      await run.hosted(Meter.guard(ctx, installation.loads), authored),
  });
  const described = Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: run,
  });
  return Object.defineProperty(described, "__embeddedDeclared", { get: () => declared.kinds });
}

/** {@link Write}, {@link Faithful} */
export class Mutation {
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

  /** {@link Added} */
  async hosted(ctx: Ctx, authored: Record<string, unknown>): Promise<unknown> {
    const { result, capture } = await this.run(ctx, authored);
    if (capture.touches(this.installation.memberships))
      throw hostedError(
        "EMBEDDED_UNHELD",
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
    run.capture.deferRoots();
    try {
      await this.declaration.sealed.ensure(run.capture, authored);
      const result = await run.handle(this.handler, authored);
      run.opens.unsealed();
      await run.settle();
      const author = new Writes(run.capture, this.installation);
      const writes = await author.entries();
      await run.close();
      const bump = run.capture.fenced();
      const logged = writes.filter(
        ({ inserted, kind, value }) =>
          HeldKind.decode(kind) === undefined &&
          (!inserted || (kind !== undefined && unnamedValue(kind, value))),
      );
      const handles =
        writes.length === 0 && bump.length === 0 ? undefined : await Settles.handles();
      const rooms = [];
      for (const [key, cells] of run.capture.cells) {
        const [table = "", rowId = ""] = key.split("\u0000");
        if (!this.installation.roomed(table) || cells.size === 0) continue;
        const room = this.installation.room(table, rowId, run.capture.left(table, rowId));
        const { units } = Embedded.decode(await run.capture.found(table, rowId));
        rooms.push({
          table,
          rowId,
          ...(typeof room === "string" ? { room } : {}),
          cells: [...cells],
          ...(units.length === 0 ? {} : { units: [...units] }),
        });
      }
      const asking = await this.asking(run.capture, writes);
      if (logged.length > 0 || bump.length > 0)
        Meter.held(
          await ctx.meta.getTransactionMetrics(),
          Meter.plus(
            this.installation.loads.of(component.fields.hosted),
            Meter.plus(Meter.fences(bump.length), Meter.times(Meter.UNFENCED, bump.length)),
          ),
        );
      const audiences = run.capture.cross();
      // docs/spec/storage/component/tables.md, Crossed
      const answered =
        logged.length === 0 &&
        bump.length === 0 &&
        rooms.length === 0 &&
        asking.held.length === 0 &&
        audiences.length === 0
          ? undefined
          : await ctx.runMutation(component.fields.hosted, {
              audiences: audiences.map(({ table, row, refuse }) => ({
                table,
                row,
                refuse: [...refuse],
              })),
              held: asking.asked,
              writes: await Promise.all(logged.map(async (write) => await author.hosting(write))),
              bump,
              ...(handles === undefined ? {} : { handles }),
              ...(rooms.length === 0 ? {} : { rooms }),
            });
      if (answered?.kind === "refused")
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          audiences[answered.at]?.message ?? "a sealed write's audience refuses it",
        );
      const { renders } = await this.held(
        run.capture,
        asking,
        answered?.kind === "reset"
          ? "reset"
          : answered?.kind === "owed"
            ? { reminting: answered.index }
            : (answered?.held ?? []),
      );
      const appended =
        answered === undefined
          ? { logged: [], named: [], woken: [], units: [] }
          : answered.kind === "reset"
            ? null
            : answered.kind === "owed"
              ? "owed"
              : answered;
      const held = appended === "owed" ? null : appended;
      if (held !== null) run.capture.lineages.hand(held.named, []);
      const logs = new Map((held?.logged ?? []).map((entry) => [entry.field, entry]));
      const woken = new Set(held?.woken);
      const stamped: { log: string; digest: string; raises: boolean }[] = [];
      const rows = new Map<string, { table: string; rowId: string }>();
      for (const { table, rowId, field, ref, value, inserted, kind } of logged) {
        const log = logs.get(ref);
        const row = inserted ? {} : await run.capture.base(table, rowId);
        const stored =
          appended === "owed" && value !== undefined && kind !== undefined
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
      await this.units(run.capture, renders, held?.units ?? []);
      await run.capture.render(renders);
      await run.capture.unseat();
      if (stamped.length > 0) await ctx.runMutation(component.fields.rendered, { writes: stamped });
      return { result, capture: run.capture };
    } catch (error) {
      // docs/spec/fields/sealed.yaml, Rooted
      await run.capture.audited();
      /** {@link RefusalCodes} */
      throw (await new Meter(ctx).refuse(error)) ?? error;
    }
  }

  /** {@link Write}, {@link Atomicity}, {@link Hosted}, {@link Removed}, {@link HostedReset}, {@link Minted} */
  async hold(
    ctx: Ctx,
    capture: Capture,
    writes: readonly Entry[],
    handles?: Handles,
  ): Promise<{ renders: Render[]; hosted: HostedRow[] }> {
    const asking = await this.asking(capture, writes);
    if (asking.held.length === 0) return { renders: [], hosted: [] };
    const { component } = this.installation;
    const answers = await ctx.runMutation(component.chunks.hosted, {
      fields: asking.asked,
      ...(handles === undefined ? {} : { handles }),
    });
    return await this.held(capture, asking, answers);
  }

  /** {@link Hold} */
  async asking(capture: Capture, writes: readonly Entry[]) {
    const held = [];
    for (const { table, rowId, field, ref, value, inserted, kind: declared } of writes) {
      const kind = HeldKind.decode(declared);
      if (inserted || kind === undefined) continue;
      const row = await capture.found(table, rowId);
      held.push({ table, rowId, field, ref, value, kind, row });
    }
    const asked = held.map(({ table, rowId, field, ref, value, kind, row }) => {
      const entry = entryOf(row, field);
      const seen = capture.views?.seen(ref);
      return {
        field: ref,
        table,
        rowId,
        name: field,
        kind,
        value: valueOf(row, field, kind),
        rest: Folds.rest(row, field),
        ...(entry === undefined ? {} : { entry }),
        written: value ?? emptyValue(kind) ?? null,
        ...(seen === undefined ? {} : { seen }),
      };
    });
    return { held, asked };
  }

  /** {@link Hold} */
  async held(
    capture: Capture,
    { held, asked }: Awaited<ReturnType<Mutation["asking"]>>,
    answers: "reset" | { reminting: number } | HostedField[],
  ): Promise<{ renders: Render[]; hosted: HostedRow[] }> {
    const renders: Render[] = [];
    const rows: HostedRow[] = [];
    const entries = new Map<string, { table: string; rowId: string; value: Embedded }>();
    for (const [at, { table, rowId, field, ref, value, kind, row }] of held.entries()) {
      if (answers === "reset") {
        renders.push({ table, rowId, field, value });
        continue;
      }
      if (!Array.isArray(answers)) {
        renders.push({
          table,
          rowId,
          field,
          value: value === undefined ? value : Remint.value(kind, value, answers.reminting),
        });
        continue;
      }
      const hosted = answers[at];
      if (hosted === undefined || hosted === "unchanged") continue;
      const { folded } = hosted;
      rows.push({
        field: ref,
        table,
        rowId,
        name: field,
        value:
          folded.kind === "folded" && folded.value !== undefined
            ? folded.value
            : asked[at]?.written,
        writer: hosted.row.writer,
        index: hosted.row.index,
        records: hosted.row.records,
      });
      if (folded.kind !== "folded" || !folded.entered) continue;
      if (
        folded.shown &&
        folded.value !== undefined &&
        (value !== undefined || shows(await capture.known(table, rowId), field, kind, folded.value))
      )
        renders.push({ table, rowId, field, value: folded.value });
      const key = `${table}\u0000${rowId}`;
      const entered = entries.get(key) ?? { table, rowId, value: Embedded.decode(row) };
      entered.value = entered.value.with({ ...entered.value.versions, [field]: folded.version });
      entries.set(key, entered);
    }
    for (const { table, rowId, value } of entries.values())
      renders.push({ table, rowId, field: EMBEDDED, value: value.value ?? {} });
    return { renders, hosted: rows };
  }

  /** {@link Ranked} */
  private async units(
    capture: Capture,
    renders: Render[],
    written: readonly Rendered[],
  ): Promise<void> {
    const rows = Map.groupBy(written, ({ table, rowId }) => `${table}\u0000${rowId}`);
    const rendered = new Map<string, number>();
    for (const [at, render] of renders.entries())
      if (render.field === EMBEDDED) rendered.set(`${render.table}\u0000${render.rowId}`, at);
    for (const [key, row] of rows) {
      const [{ table, rowId }] = row;
      const units = row.map(({ unit }) => unit);
      const at = rendered.get(key);
      const base =
        at === undefined
          ? Embedded.decode(await capture.found(table, rowId))
          : Embedded.decode({ [EMBEDDED]: renders[at]?.value });
      const value = base.placing(units).value ?? {};
      if (at === undefined) renders.push({ table, rowId, field: EMBEDDED, value });
      else renders[at] = { table, rowId, field: EMBEDDED, value };
    }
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
    const moved = applyCuts(fieldValue(row, field), cuts);
    return moved === undefined ? undefined : await capture.lineages.hosted(table, field, moved);
  }
}
