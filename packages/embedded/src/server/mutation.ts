import { Rows as Keyed } from "../lib/rows";
import { Loaded } from "../component/loaded";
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

import { Rows } from "../component/sequenced/dropped";
import { Meter } from "../component/meter";
import { type Cut, applyCuts } from "../component/sequenced/cut";
import { Domain } from "../lib/domain";
import { EmbeddedDefinitionError, errorMessage, hostedError } from "../lib/error";
import { hashValue } from "../lib/hash";
import { type HostedIds, validateJson, worded } from "../client/validate";
import { fieldValue } from "../schema/field";
import { sealedAudiences } from "../schema/meta";
import type { Handles } from "../component/handles";
import type { Deferral, HostedRow } from "./batch";
import type { HostedField } from "../component/chunks";
import { type Render, Recorder } from "./recorder";
import type { Installation } from "./installation";
import { Digests } from "./digests";
import type { MutationCtx } from "./replicated";
import { Run } from "./run";
import { Declared } from "./declared";
import { emptyValue, unnamedValue } from "../sequence/schema";
import { DocumentSize } from "../lib/size";
import { Folds } from "./folds";
import { EMBEDDED, Embedded, type Written as Rendered } from "../schema/embedded";
import { entryOf, Settles, shows, valueOf } from "./settles";
import { HeldKind } from "./held";
import { Principal } from "./principal";
import { Remint } from "./remint";
import { Transport } from "./transport";
import { type Entry, Writes } from "./writes";
import type { Atomicity, Write } from "../../../../docs/spec/fields/hosted.yaml";
import type { Faithful, Hosted, Removed } from "../../../../docs/spec/fields/log.yaml";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Refused } from "../../../../docs/spec/sync/keys.yaml";
import type { Unframed } from "../../../../docs/spec/sync/peers.yaml";
import type { Hosted as HostedReset, Minted } from "../../../../docs/spec/sync/reset.md";
import type { RefusalCodes } from "../../../../docs/spec/queries/watches.yaml";

export type MutationDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

type MutationHandler = (ctx: MutationCtx, args: unknown) => unknown;
type Ctx = GenericMutationCtx<GenericDataModel>;

export function replicatedMutation<Visibility extends FunctionVisibility, Definition>(
  base: MutationBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: MutationDefinition<Definition>,
): RegisteredMutation<Visibility, never, unknown> {
  const handler = definition.handler as MutationHandler;
  const args = definition.args ? asObjectValidator(definition.args) : undefined;
  if (args !== undefined && args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded mutation arguments must be an object validator.");
  }
  const declared = new Declared(args?.fields, definition.returns ?? undefined);
  const run = new Mutation(installation, handler, declared);
  const registered = base({
    get args() {
      if (args !== undefined) sealedAudiences(args.fields, installation.audienced);
      return declared.redacted;
    },
    get returns() {
      return declared.returned;
    },
    handler: async (ctx: Ctx, authored: unknown) =>
      await run.hosted(
        Meter.guard(ctx, new Loaded(ctx.meta, installation.loads, { kind: "unstarted" })),
        authored,
      ),
  });
  const described = Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: run,
  });
  return Object.defineProperties(described, {
    __embeddedDeclared: { get: () => declared.kinds },
    __embeddedAudiences: { get: () => declared.sealed.audiences },
  });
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

  /** {@link Refused} */
  async hosted(ctx: Ctx, authored: unknown): Promise<unknown> {
    const { result, capture } = await this.run(ctx, authored);
    await capture.decides(new Digests(undefined, new Map(), "", new Map()));
    return result;
  }

  async run(ctx: Ctx, authored: unknown): Promise<{ result: unknown; capture: Recorder }> {
    const { component } = this.installation;
    const run = new Run(ctx, this.installation, undefined);
    run.capture.place();
    try {
      await this.declaration.sealed.ensure(run.capture, authored);
      const result = await run.handle(this.handler, authored);
      run.opens.unsealed();
      await run.settle();
      const author = new Writes(run.capture, this.installation);
      const writes = await author.entries();
      // docs/spec/fields/log.yaml, Collected; docs/spec/runtime/limits/transactions.yaml, Overhead
      const dropped = run.capture.dropped.splice(0);
      await run.close();
      const handles = writes.length === 0 ? undefined : await Settles.handles();
      const asking = await this.asking(run.capture, writes);
      const { logged } = asking;
      const audiences = run.capture.cross();
      const senders = await run.capture.senders();
      // docs/spec/storage/component/tables.md, Crossed
      const answered =
        logged.length === 0 &&
        asking.held.length === 0 &&
        audiences.length === 0 &&
        dropped.length === 0 &&
        senders.length === 0
          ? undefined
          : await ctx.runMutation(component.fields.hosted, {
              audiences: Mutation.#audiences(audiences),
              held: asking.asked,
              owed: asking.owed,
              writes: await Promise.all(logged.map(async (write) => await author.hosting(write))),
              ...(handles === undefined ? {} : { handles }),
              ...(dropped.length === 0 ? {} : { dropped: Rows.encode(dropped) }),
              ...(senders.length === 0 ? {} : await Principal.signs(ctx, senders)),
            });
      if (answered?.kind === "refused") throw Mutation.#refused(audiences, answered.at);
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
          ? { logged: [], named: [], woken: [] }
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
      const rows = new Keyed<{ table: string; rowId: string }>();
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
        if (log?.log !== undefined && digest !== log.digest)
          stamped.push({ log: log.log, digest, raises: false });
        if (woken.has(ref)) rows.set(table, rowId, { table, rowId });
      }
      for (const [table, rowId] of rows.entries())
        await new Settles(ctx.scheduler).logged(table, rowId);
      await this.units(run.capture, renders, run.capture.placed);
      await run.capture.render(renders);
      await run.capture.unseat();
      if (stamped.length > 0) await ctx.runMutation(component.fields.rendered, { writes: stamped });
      return { result, capture: run.capture };
    } catch (error) {
      // docs/spec/fields/sealed.yaml, Rooted
      const audiences = run.capture.cross();
      if (audiences.length > 0) {
        const answered = await ctx.runMutation(component.fields.hosted, {
          audiences: Mutation.#audiences(audiences),
          held: [],
          owed: {},
          writes: [],
        });
        if (answered.kind === "refused") throw Mutation.#refused(audiences, answered.at);
      }
      /** {@link RefusalCodes} */
      throw (await new Meter(ctx).refuse(error)) ?? error;
    }
  }

  /** {@link Write}, {@link Atomicity}, {@link Hosted}, {@link Removed}, {@link HostedReset}, {@link Minted} */
  async hold(
    ctx: Ctx,
    capture: Recorder,
    writes: readonly Entry[],
    handles?: Handles,
  ): Promise<{ renders: Render[]; hosted: HostedRow[]; outweighed: string[] }> {
    const asking = await this.asking(capture, writes);
    if (asking.held.length === 0) return { renders: [], hosted: [], outweighed: [] };
    const { component } = this.installation;
    const answers = await ctx.runMutation(component.chunks.hosted, {
      fields: asking.asked,
      ...(handles === undefined ? {} : { handles }),
    });
    return {
      ...(await this.held(capture, asking, answers)),
      outweighed: !Array.isArray(answers)
        ? []
        : asking.asked.flatMap(({ field }, at) => {
            const answer = answers[at];
            return typeof answer === "object" && answer.outweighed === true ? [field] : [];
          }),
    };
  }

  /** {@link Hold} */
  async asking(capture: Recorder, writes: readonly Entry[]) {
    const held = [];
    for (const { table, rowId, field, ref, value, inserted, kind: declared } of writes) {
      const kind = HeldKind.decode(declared);
      if (inserted || kind === undefined) continue;
      const row = await capture.found(table, rowId);
      held.push({ table, rowId, field, ref, value, kind, row });
    }
    // docs/spec/runtime/limits/transactions.yaml, Ranged
    const logged = writes.filter(
      ({ inserted, kind, value }) =>
        HeldKind.decode(kind) === undefined &&
        (!inserted || (kind !== undefined && unnamedValue(kind, value))),
    );
    const owing = new Keyed<number>();
    for (const { table, id, bytes } of capture.owing) owing.set(table, id, bytes);
    for (const [table, rowId, row] of (await capture.due(logged)).entries())
      owing.set(table, rowId, DocumentSize.value(row));
    const due = held.length === 0 ? undefined : await capture.due([...logged, ...held]);
    const names = new Keyed<string[]>();
    for (const { table, rowId, field } of held) names.group(table, rowId, field);
    const framed = new Keyed<ReturnType<typeof Folds.framed>>();
    for (const [table, rowId, fields] of names.entries()) {
      const row = (await capture.known(table, rowId)) ?? {};
      const { base, versions } = Folds.framed(due?.get(table, rowId) ?? row, fields);
      framed.set(table, rowId, { base, versions, stored: Folds.framed(row, fields).stored });
      if (owing.has(table, rowId)) owing.set(table, rowId, base);
    }
    const asked = held.map(({ table, rowId, field, ref, value, kind, row }) => {
      const entry = entryOf(row, field);
      const { base = 0, versions = 0, stored } = framed.get(table, rowId) ?? {};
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
        framed: {
          row: { table, id: rowId },
          base,
          versions,
          stored: stored?.get(field) ?? 0,
          ...(row?.[field] === undefined ? { absent: true as const } : {}),
          ...(owing.has(table, rowId) ? { owed: true as const } : {}),
        },
      };
    });
    const owed = Recorder.unwritten([...owing.entries()].map(([, , bytes]) => ({ bytes })));
    return { held, asked, owed, logged };
  }

  /** {@link Hold} */
  async held(
    capture: Recorder,
    { held, asked }: Awaited<ReturnType<Mutation["asking"]>>,
    answers: "reset" | { reminting: number } | HostedField[],
  ): Promise<{ renders: Render[]; hosted: HostedRow[] }> {
    const renders: Render[] = [];
    const rows: HostedRow[] = [];
    const entries = new Keyed<{ table: string; rowId: string; value: Embedded }>();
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
      const entered = entries.get(table, rowId) ?? { table, rowId, value: Embedded.decode(row) };
      entered.value = entered.value.with({ ...entered.value.versions, [field]: folded.version });
      entries.set(table, rowId, entered);
    }
    for (const [table, rowId, { value }] of entries.entries())
      renders.push({ table, rowId, field: EMBEDDED, value: value.value ?? {} });
    return { renders, hosted: rows };
  }

  /** {@link Unframed} */
  private async units(
    capture: Recorder,
    renders: Render[],
    written: readonly Rendered[],
  ): Promise<void> {
    const rows = new Keyed<Rendered[]>();
    for (const each of written) rows.group(each.table, each.rowId, each);
    const rendered = new Keyed<number>();
    for (const [at, render] of renders.entries())
      if (render.field === EMBEDDED) rendered.set(render.table, render.rowId, at);
    for (const [table, rowId, row] of rows.entries()) {
      const at = rendered.get(table, rowId);
      const base =
        at === undefined
          ? Embedded.decode(await capture.found(table, rowId))
          : Embedded.decode({ [EMBEDDED]: renders[at]?.value });
      const value = base.placing(row).value ?? {};
      if (at === undefined) renders.push({ table, rowId, field: EMBEDDED, value });
      else renders[at] = { table, rowId, field: EMBEDDED, value };
    }
  }

  /** {@link Rooted} */
  static #audiences(this: void, audiences: readonly Deferral["root"][]) {
    return audiences.map(({ table, row, refuse }) => ({ table, row, refuse: [...refuse] }));
  }

  /** {@link Rooted} */
  static #refused(this: void, audiences: readonly Deferral["root"][], at: number): Error {
    return hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      audiences[at]?.message ?? "a sealed write's audience refuses it",
    );
  }

  refusal(value: unknown, ids: HostedIds): string | undefined {
    const { returns } = this.declaration;
    if (returns === undefined) return undefined;
    try {
      validateJson(value, returns, worded.returned, ids);
      return undefined;
    } catch (error) {
      return errorMessage(error);
    }
  }

  async rendered(
    capture: Recorder,
    row: GenericDocument,
    table: string,
    field: string,
    cuts: readonly Cut[],
  ): Promise<Value | undefined> {
    const moved = applyCuts(fieldValue(row, field), cuts);
    return moved === undefined ? undefined : await capture.lineages.hosted(table, field, moved);
  }
}
