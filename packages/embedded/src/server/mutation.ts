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
import type { Capture, Render } from "./capture";
import type { Installation } from "./installation";
import type { MutationCtx } from "./replicated";
import { Run } from "./run";
import { Declared } from "./declared";
import { type Kind, Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import { Folds, type Wake } from "./folds";
import { EMBEDDED } from "../schema/table";
import { entryOf, Settles, shows, valueOf } from "./settles";
import { HeldKind } from "./held";
import { Transport } from "./transport";
import { type Entry, Writes } from "./writes";
import type { Inserted, Write } from "../../../../docs/spec/fields/hosted.yaml";
import type { Opaque } from "../../../../docs/spec/fields/kinds.yaml";
import type { Hosted, Removed, Written } from "../../../../docs/spec/fields/log.yaml";
import type { Added } from "../../../../docs/spec/sync/keys.yaml";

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
      return run.hosted(Meter.guard(ctx), authored);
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
        ({ inserted, kind }) => !inserted && HeldKind.decode(kind) === undefined,
      );
      const renders = await this.hold(ctx, run.capture, writes, true);
      const appended =
        logged.length === 0 && bump.length === 0
          ? { logged: [], named: [], woken: [] }
          : await ctx.runMutation(component.fields.hosted, {
              writes: await Promise.all(logged.map(async (write) => await author.hosting(write))),
              bump,
            });
      if (appended !== null) run.capture.lineages.hand(appended.named, []);
      const logs = new Map((appended?.logged ?? []).map((entry) => [entry.field, entry]));
      const woken = new Set(appended?.woken);
      const stamped: { log: string; digest: string; raises: boolean }[] = [];
      for (const { table, rowId, field, ref, value } of logged) {
        const log = logs.get(ref);
        const row = await run.capture.base(table, rowId);
        const stored =
          log === undefined || row === null
            ? value
            : await this.rendered(run.capture, row, table, field, log.cuts);
        renders.push({ table, rowId, field, value: stored });
        const digest = hashValue(Domain.PLAIN, stored ?? null);
        if (log !== undefined && digest !== log.digest)
          stamped.push({ log: log.log, digest, raises: false });
        if (woken.has(ref)) await new Settles(ctx.scheduler).field(ref);
      }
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
   * row beside it left a value ({@link Removed}). A field of a row the run inserted is bare, but
   * where `assigns`, the run being the deployment's own, and its value holds an item without an
   * `_id`: that one starts from the empty value ({@link Inserted}).
   */
  async hold(
    ctx: Ctx,
    capture: Capture,
    writes: readonly Entry[],
    assigns = false,
  ): Promise<Render[]> {
    const { component } = this.installation;
    const renders: Render[] = [];
    const entries = new Map<string, { table: string; rowId: string; value: object }>();
    const wakes = new Map<string, Wake>();
    for (const { table, rowId, field, ref, value, inserted, kind: declared } of writes) {
      const kind = HeldKind.decode(declared);
      if (kind === undefined || (inserted && !(assigns && Mutation.#unnamed(kind, value))))
        continue;
      const row = await capture.found(table, rowId);
      const entry = inserted ? undefined : entryOf(row, field);
      const written = value ?? Schema.empty(kind) ?? null;
      const seen = capture.views?.seen(ref);
      const hosted = await ctx.runMutation(component.chunks.hosted, {
        field: ref,
        table,
        rowId,
        name: field,
        kind,
        value: inserted ? (Schema.empty(kind) ?? null) : valueOf(row, field, kind),
        rest: Folds.rest(row, field),
        ...(entry === undefined ? {} : { entry }),
        written,
        ...(seen === undefined ? {} : { seen }),
      });
      const key = `${table}\u0000${rowId}`;
      if (typeof hosted === "object") {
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
        const wake = wakes.get(key) ?? { table, rowId, fields: [] };
        wake.fields.push({ field: ref, name: field });
        wakes.set(key, wake);
      }
    }
    for (const { table, rowId, value } of entries.values())
      renders.push({ table, rowId, field: EMBEDDED, value });
    await new Settles(ctx.scheduler).rows([...wakes.values()]);
    return renders;
  }

  /** Whether `value` holds an object list item or tree node without an `_id`, which takes the one
   * its commit assigns ({@link Opaque}). */
  static #unnamed(this: void, kind: Kind, value: Value | undefined): boolean {
    switch (kind.kind) {
      case "map": {
        const fields = Values.object(value);
        return (
          fields !== undefined &&
          kind.fields.some(([name, inner]) => Mutation.#unnamed(inner, fields[name]))
        );
      }
      case "list":
      case "tree":
        return (
          kind.item.kind === "map" &&
          Array.isArray(value) &&
          value.some((item) => typeof Values.get(item, "_id") !== "string")
        );
      default:
        return false;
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
    const moved = Cuts.apply(fieldValue(row, field), cuts);
    return moved === undefined ? undefined : await capture.lineages.hosted(table, field, moved);
  }
}
