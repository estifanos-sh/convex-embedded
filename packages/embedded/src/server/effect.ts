import { ConvexError, type Infer, type ValidatorJSON } from "convex/values";
import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import type { cutValidator, mergeEffectValidator } from "../component/model";
import { bytesHash, canonicalJson } from "../lib/hash";
import { SEED_ACTOR } from "../merge/identity";
import { Editor, type LocatedScalar } from "../merge/editor";
import type { Diff } from "../merge/diff";
import { Patch } from "../merge/patch";
import { Token } from "../merge/token";
import type { Value } from "convex/values";
import { MemberSchema } from "../merge/member";
import { ADMISSION_CODES, Refusal } from "../merge/refusal";
import type { Capture } from "./capture";
import { convexErrorData, replayFailure, type InsertMatch } from "./replay";
import type { MergeFields } from "./define";
import type { Installation } from "./installation";
import type { MergeField } from "../schema/define";
import { Frame } from "../merge/frame";
import { Edit } from "../component/merge/edit";
import { diffed, hostedWrite, placements } from "./edits";
import { Nested } from "../merge/nested";
import { Structure } from "../merge/structure";
import { record } from "../lib/record";
import { documentShape } from "../schema/shape";
import { rootKind } from "../component/merge/engine";

function refused(message: string): ConvexError<{ code: string; message: string }> {
  return new ConvexError({ code: "EMBEDDED_MERGE_EFFECT", message });
}

type MergeEffect = Infer<typeof mergeEffectValidator>;

type Carried = {
  readonly effect: MergeEffect;
  readonly frame: Frame;
  readonly kind: MergeField["kind"];
  cut?: Promise<Infer<typeof cutValidator>>;
};

export class EffectCursor {
  private initialized = 0;
  private readonly initializerEffects: MergeEffect[];
  private readonly intentEffects: MergeEffect[];
  private readonly rowBindings = new Map<string, string>();
  private readonly boundRows = new Set<string>();
  private readonly operated = new Set<string>();
  /** Each carried group by the field it edits, with the base its author held. */
  readonly #carried = new Map<string, Carried>();
  /** The editor a revision restore authored a carried group through, by the field it edits. */
  private readonly mergeFields: MergeFields;
  /**
   * The carried effects the deployment's run does not take, which commit nothing: the seeds of
   * device rows it did not make, and the groups of fields it does not write.
   */
  readonly #dropped = new Set<MergeEffect>();
  /** The first carried effect found wrong: the replay fails on it, whatever the handler did. */
  #fault: ConvexError<{ code: string; message: string }> | undefined;

  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly installation: Installation,
    private readonly capture: Capture,
    private readonly effects: MergeEffect[],
  ) {
    this.mergeFields = installation.mergeFields;
    const boundary = effects.findIndex((effect) => effect.intent.op !== "initialize");
    const split = boundary === -1 ? effects.length : boundary;
    this.initializerEffects = effects.slice(0, split);
    this.intentEffects = effects.slice(split);
    if (this.intentEffects.some((effect) => effect.intent.op === "initialize")) {
      throw refused("merge seed initializers must precede every operation effect.");
    }
  }

  all(): MergeEffect[] {
    return this.effects
      .filter((effect) => !this.#dropped.has(effect))
      .map((effect) => this.hosted(effect));
  }

  /** Whether a carried group edits the field: the replay reads it at the group's cut, unwitnessed. */
  carries(table: string, rowId: string, field: string): boolean {
    return this.#carried.has(JSON.stringify([table, rowId, field]));
  }

  /**
   * Binds each carried seed to the row the deployment's run inserted for it, and answers the
   * seeds the deployment authors itself: each field of a row the run made that no carried seed
   * names. A seed of a row the run did not make is dropped with that row.
   */
  async initializers(
    values: Array<{ table: string; rowId: string; field: string; value: unknown }>,
    inserts: InsertMatch,
  ): Promise<Array<{ table: string; rowId: string; field: string; value: unknown }>> {
    for (const { id, localId } of inserts.taken) {
      if (localId === undefined) continue;
      this.rowBindings.set(localId, id);
      this.boundRows.add(id);
    }
    const pending = new Map<string, Array<{ rowId: string; fields: Map<string, unknown> }>>();
    for (const value of values) {
      if (this.operated.has(`${value.table}\u0000${value.rowId}\u0000${value.field}`)) continue;
      const rows = pending.get(value.table) ?? [];
      const row = rows.find((entry) => entry.rowId === value.rowId) ?? {
        rowId: value.rowId,
        fields: new Map<string, unknown>(),
      };
      if (!rows.includes(row)) rows.push(row);
      row.fields.set(value.field, value.value);
      pending.set(value.table, rows);
    }
    for (const effect of this.initializerEffects) {
      if (inserts.dropped.has(effect.rowId)) {
        this.initialized += 1;
        this.#dropped.add(effect);
        continue;
      }
      const rows = pending.get(effect.table) ?? [];
      const bound = this.rowBindings.get(effect.rowId);
      const row = bound === undefined ? rows[0] : rows.find((entry) => entry.rowId === bound);
      const kind = this.mergeFields.get(effect.table)?.get(effect.field)?.kind;
      if (
        !row ||
        !kind ||
        !row.fields.has(effect.field) ||
        effect.kind !== kind ||
        effect.actorId !== SEED_ACTOR ||
        canonicalJson("value" in effect.intent ? effect.intent.value : undefined) !==
          canonicalJson(row.fields.get(effect.field)) ||
        !this.bindRow(effect, effect.table, row.rowId)
      ) {
        throw refused("merge initializer does not match its logical insert value.");
      }
      row.fields.delete(effect.field);
      if (row.fields.size === 0) rows.splice(rows.indexOf(row), 1);
      this.initialized += 1;
      await this.capture.writeMerge(this.hosted(effect));
    }
    return [...pending].flatMap(([table, rows]) =>
      rows.flatMap(({ rowId, fields }) =>
        [...fields].map(([field, value]) => ({ table, rowId, field, value })),
      ),
    );
  }

  /**
   * Whether the run's row `id` holds every value the device seeded its insert `localId` with;
   * `undefined` when the device seeded nothing there, so its insert takes the run's in order.
   */
  fits(
    localId: string,
    id: string,
    values: ReadonlyArray<{ table: string; rowId: string; field: string; value: unknown }>,
  ): boolean | undefined {
    const seeds = this.initializerEffects.filter((effect) => effect.rowId === localId);
    if (seeds.length === 0) return undefined;
    return seeds.every((effect) => {
      const held = values.find((value) => value.rowId === id && value.field === effect.field);
      return (
        held !== undefined &&
        canonicalJson("value" in effect.intent ? effect.intent.value : undefined) ===
          canonicalJson(held.value)
      );
    });
  }

  /** Throws the carried effect found wrong, if any: a protocol fault, never a rejection. */
  faulted(): void {
    if (this.#fault !== undefined) throw this.#fault;
  }

  /**
   * Takes every carried group before the handler runs: each names one field, and the handler's
   * reads of that field answer it at the cut the group's context names.
   */
  async prepare(): Promise<void> {
    for (const effect of this.intentEffects) {
      const declared = this.mergeFields.get(effect.table)?.get(effect.field);
      const key = JSON.stringify([effect.table, effect.rowId, effect.field]);
      if (
        declared === undefined ||
        effect.kind !== declared.kind ||
        effect.intent.op !== "merge" ||
        this.#carried.has(key)
      )
        throw refused("Missing, repeated, or mismatched merge effect.");
      if (declared.kind === "set")
        memberCheck(declared.member, effect.payload, effect.table, effect.rowId);
      if (
        effect.effectId.length === 0 ||
        effect.payload.byteLength === 0 ||
        effect.hash !== (await bytesHash(effect.payload)) ||
        ("updateHash" in effect.intent && effect.intent.updateHash !== effect.hash)
      ) {
        throw refused("merge effect identity or causal bytes are invalid.");
      }
      let frame: Frame;
      try {
        frame = Frame.decode(new Uint8Array(effect.payload));
      } catch (error) {
        if (!(error instanceof Refusal)) throw error;
        throw replayFailure(
          "EMBEDDED_INADMISSIBLE",
          [{ table: effect.table, rowId: effect.rowId }],
          undefined,
          error.code,
        );
      }
      const carried: Carried = { effect, frame, kind: declared.kind };
      this.#carried.set(key, carried);
      this.capture.preview(effect.table, effect.rowId, effect.field, () => this.#base(carried));
    }
  }

  /**
   * Every carried group consumed; answers whether each is exactly the group the handler's write
   * compiles to against the cut its author held, and whether every collaborative write no group
   * carries leaves its field as it stands. Either kind of mismatch is refused unless the
   * handler's own reads moved (`mismatch`): a write the device committed without its group would
   * otherwise settle applied and land nowhere.
   */
  async finish(): Promise<boolean> {
    this.faulted();
    if (this.initialized !== this.initializerEffects.length)
      throw refused("Mutation did not consume every carried merge effect.");
    const written = new Map(
      this.capture
        .merged()
        .map((write) => [JSON.stringify([write.table, write.id, write.field]), write]),
    );
    for (const [key, write] of written)
      if (!this.#carried.has(key) && (await this.#moves(write))) return false;
    for (const [key, carried] of this.#carried) {
      const write = written.get(key);
      // The run wins: a group whose field the run does not write is not admitted, and the
      // settlement leaves it unacknowledged, so the device keeps it refused.
      if (write === undefined) {
        this.#dropped.add(carried.effect);
        continue;
      }
      const { effect, frame, kind } = carried;
      const at = { table: effect.table, rowId: effect.rowId, field: effect.field, kind };
      // A group whose cut predates the checkpoint is judged by its admission alone.
      if ((await this.#cutOf(carried)).stale === true) {
        this.operated.add(`${effect.table}\u0000${effect.rowId}\u0000${effect.field}`);
        await this.capture.writeMerge(this.hosted(effect));
        continue;
      }
      // The handler wrote hosted ids; the device's group holds lineage ids.
      const value = await this.capture.lineages.lineage(effect.table, effect.field, write.value);
      const scope = { lineage: frame.lineage };
      const opened = { group: frame.groupId, scope };
      let editor: Editor;
      const declared = this.mergeFields.get(effect.table)?.get(effect.field);
      const marked = declared?.kind === "text" && declared.marks === true;
      if (kind === "doc" || marked) {
        const cut = await this.#cutOf(carried);
        editor = new Editor(kind, {
          open: () => Promise.resolve(opened),
          read: () => Promise.reject(refused("A document's cut answers its diff's reads.")),
        });
        const structure = new Structure(
          record(cut.structure?.table) ?? {},
          placements(cut.structure?.placements),
          scope,
        );
        const nested = new Nested(editor, structure);
        await hostedWrite(() =>
          marked
            ? nested.text(cut.value, value)
            : nested.write(
                documentShape(
                  { mergeFields: [...(this.mergeFields.get(effect.table)?.values() ?? [])] },
                  effect.field,
                ),
                cut.value,
                value,
              ),
        );
        if (editor.empty) return false;
      } else {
        const diff = diffed(kind, await this.#base(carried), value);
        if (diff.empty) return false;
        const located = await this.#located(at, effect.payload, frame, diff);
        editor = new Editor(kind, {
          open: () => Promise.resolve(opened),
          read: (request) => {
            const index = Number((request.args as { index?: bigint }).index);
            return Promise.resolve((located.get(index) ?? null) as never);
          },
        });
        await new Patch(editor).write(diff);
      }
      this.operated.add(`${effect.table}\u0000${effect.rowId}\u0000${effect.field}`);
      await this.capture.writeMerge(this.hosted(effect));
      if (!(await Edit.verify(editor.plan(), frame, rootKind(kind)))) return false;
    }
    return true;
  }

  /**
   * Whether a write no group carries changes its field from what the deployment holds: whether
   * it compiles, against the field as it stands, to any operation at all.
   */
  async #moves(write: { table: string; id: string; field: string; value: Value }) {
    const declared = this.mergeFields.get(write.table)?.get(write.field);
    if (declared === undefined) return false;
    const { kind } = declared;
    const marked = kind === "text" && declared.marks === true;
    const at = { table: write.table, rowId: write.id, field: write.field, kind };
    const cut = await this.#admitted(
      this.ctx.runQuery(this.installation.component.protocol.cut, {
        ...at,
        indexes: [],
        ...(kind === "doc" && declared.shape !== undefined ? { shape: declared.shape } : {}),
        ...(marked ? { shape: { kind: "text", marks: true } } : {}),
      }),
    );
    const value = await this.capture.lineages.lineage(write.table, write.field, write.value);
    if (kind !== "doc" && !marked) return !diffed(kind, cut.value, value).empty;
    const lineage = cut.structure?.lineage;
    const scope = { lineage: new Uint8Array(lineage ?? new ArrayBuffer(0)) };
    const editor = new Editor(kind, {
      open: () => Promise.resolve({ group: new Uint8Array(24), scope }),
      read: () => Promise.reject(refused("A field's cut answers its diff's reads.")),
    });
    const structure = new Structure(
      record(cut.structure?.table) ?? {},
      placements(cut.structure?.placements),
      scope,
    );
    const nested = new Nested(editor, structure);
    await hostedWrite(() =>
      marked
        ? nested.text(cut.value, value)
        : nested.write(
            documentShape(
              { mergeFields: [...(this.mergeFields.get(write.table)?.values() ?? [])] },
              write.field,
            ),
            cut.value,
            value,
          ),
    );
    return !editor.empty;
  }

  /** The refusal of a carried group the handler's write does not author, its reads unmoved. */
  mismatch(): ConvexError<{ code: string; message: string }> {
    return refused("A carried merge group is not the one the mutation's write authors.");
  }

  /** The field at the cut the carried group's context names, or as it stands when that is stale. */
  async #base(carried: Carried): Promise<Value> {
    return (await this.#cutOf(carried)).value;
  }

  /** The cut the carried group's context names, read once. */
  #cutOf(carried: Carried) {
    carried.cut ??= this.#cut(carried, []);
    return carried.cut;
  }

  /** The cut the carried group's context names, with the scalar its text renders at `indexes`. */
  #cut(carried: Carried, indexes: readonly number[]) {
    const { effect, kind } = carried;
    const shape = this.mergeFields.get(effect.table)?.get(effect.field);
    return this.#admitted(
      this.ctx.runQuery(this.installation.component.protocol.cut, {
        table: effect.table,
        rowId: effect.rowId,
        field: effect.field,
        kind,
        update: effect.payload,
        indexes: [...indexes],
        ...(shape?.kind === "doc" && shape.shape !== undefined ? { shape: shape.shape } : {}),
        ...(shape?.kind === "text" && shape.marks === true
          ? { shape: { kind: "text", marks: true } }
          : {}),
      }),
    );
  }

  /**
   * A cut the component cannot build for the carried group is the group's admission verdict, not
   * the handler's: it settles `EMBEDDED_INADMISSIBLE` with its refusal, never as a rejection.
   */
  async #admitted<T>(cut: Promise<T>): Promise<T> {
    try {
      return await cut;
    } catch (error) {
      const data = convexErrorData(error);
      const refusal = ADMISSION_CODES.find((code) => code === data?.refusal);
      if (data?.code === "EMBEDDED_INADMISSIBLE" && refusal !== undefined)
        throw replayFailure("EMBEDDED_INADMISSIBLE", [], undefined, refusal);
      throw error;
    }
  }

  /** The scalar the cut renders at each index a text diff names, as a `locate` answers it. */
  async #located(
    at: { table: string; rowId: string; field: string; kind: MergeField["kind"] },
    payload: ArrayBuffer,
    frame: Frame,
    diff: Diff,
  ): Promise<Map<number, LocatedScalar>> {
    const indexes = new Set<number>();
    for (const change of diff.changes) {
      if (change.type !== "splice") continue;
      if (change.index > 0 && change.insert !== "") indexes.add(change.index - 1);
      for (let index = change.index; index < change.index + change.remove; index += 1)
        indexes.add(index);
    }
    const located = new Map<number, LocatedScalar>();
    if (indexes.size === 0) return located;
    const asked = [...indexes];
    const { scalars } = await this.#admitted(
      this.ctx.runQuery(this.installation.component.protocol.cut, {
        ...at,
        update: payload,
        indexes: asked,
      }),
    );
    const scope = { lineage: frame.lineage };
    asked.forEach((index, at) => {
      const bytes = scalars[at];
      if (bytes === null || bytes === undefined) return;
      const scalar = new Uint8Array(bytes);
      const operationId = Token.identity("operation", scope, scalar.subarray(0, 26));
      const scalarOffset = new DataView(scalar.buffer, scalar.byteOffset).getUint16(26);
      const id = Token.scalar(operationId, scalarOffset);
      located.set(
        index,
        Object.freeze({ id: Object.freeze({ ...id, operationId, scalarOffset }), value: "" }),
      );
    });
    return located;
  }

  private hosted(effect: MergeEffect): MergeEffect {
    const rowId = this.rowBindings.get(effect.rowId);
    const bound = rowId === undefined ? effect : { ...effect, rowId };
    if (bound.intent.op !== "initialize" || bound.kind !== "doc") return bound;
    const shape = documentShape(
      { mergeFields: [...(this.mergeFields.get(bound.table)?.values() ?? [])] },
      bound.field,
    );
    return { ...bound, intent: { ...bound.intent, shape } };
  }

  private bindRow(effect: MergeEffect, table: string, hostedRowId: string): boolean {
    if (effect.rowId === hostedRowId) return true;
    const bound = this.rowBindings.get(effect.rowId);
    if (bound !== undefined) return bound === hostedRowId;
    if (this.boundRows.has(hostedRowId)) return false;
    if (!this.capture.inserted(table, hostedRowId)) return false;
    if (this.capture.normalizeId(table, effect.rowId) !== null) return false;
    this.rowBindings.set(effect.rowId, hostedRowId);
    this.boundRows.add(hostedRowId);
    return true;
  }
}

// Bytes that do not decode are left for the component to refuse by its own law; only the member
// schema, which the component does not hold, is judged here.
export function memberCheck(
  member: ValidatorJSON,
  update: ArrayBuffer,
  table: string,
  rowId: string,
): void {
  try {
    new MemberSchema(member).check(new Uint8Array(update));
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    if (error.code !== "memberSchemaMismatch") return;
    throw replayFailure("EMBEDDED_INADMISSIBLE", [{ table, rowId }], undefined, error.code);
  }
}
