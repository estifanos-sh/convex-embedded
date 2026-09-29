import { ConvexError, type Infer, type ValidatorJSON } from "convex/values";
import { hostedError } from "../lib/error";
import type { GenericDataModel, GenericDatabaseWriter } from "convex/server";

import type { mergeEffectValidator } from "../component/model";
import { bytesHash, canonicalJson } from "../lib/hash";
import { SEED_ACTOR } from "../merge/identity";
import { Editor } from "../merge/editor";
import { MemberSchema } from "../merge/member";
import { Refusal } from "../merge/refusal";
import {
  assertFiniteDelta,
  assertIntentField,
  fieldValue,
  textSpliceIntent,
  validateCountAdd,
  validateSetField,
  validateTextSplice,
} from "../schema/field";
import type { Capture } from "./capture";
import { replayFailure } from "./replay";
import type { MergeFields } from "./define";
import type { EmbeddedMergeKind } from "../schema/meta";
import type { MergeIntentWriter } from "../schema/field";

function refused(message: string): ConvexError<{ code: string; message: string }> {
  return new ConvexError({ code: "EMBEDDED_MERGE_EFFECT", message });
}

type MergeEffect = Infer<typeof mergeEffectValidator>;

export class EffectCursor {
  private index = 0;
  private initialized = 0;
  private readonly initializerEffects: MergeEffect[];
  private readonly intentEffects: MergeEffect[];
  private readonly rowBindings = new Map<string, string>();
  private readonly boundRows = new Set<string>();
  private readonly operated = new Set<string>();
  private readonly edits = new Map<
    string,
    { table: string; id: string; field: string; editor: Editor }
  >();

  constructor(
    private readonly capture: Capture,
    private readonly effects: MergeEffect[],
    private readonly mergeFields: MergeFields,
  ) {
    const boundary = effects.findIndex((effect) => effect.intent.op !== "initialize");
    const split = boundary === -1 ? effects.length : boundary;
    this.initializerEffects = effects.slice(0, split);
    this.intentEffects = effects.slice(split);
    if (this.intentEffects.some((effect) => effect.intent.op === "initialize")) {
      throw refused("merge seed initializers must precede every operation effect.");
    }
  }

  all(): MergeEffect[] {
    return this.effects.map((effect) => this.hosted(effect));
  }

  async initializers(
    values: Array<{ table: string; rowId: string; field: string; value: unknown }>,
  ): Promise<void> {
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
    for (const rows of pending.values()) {
      if (rows.length > 0) {
        throw refused("A collaborative insert carried no merge initializer for one of its fields.");
      }
    }
  }

  /**
   * Consumes the group each edited field carries, in the order the mutation first edited it: the
   * group the device authored from the same edits, admitted as the bytes it is. The deployment
   * never authors it again, so its identities and counters are the device's.
   */
  async edited(): Promise<void> {
    for (const { table, id, field, editor } of this.edits.values()) {
      if (editor.empty) continue;
      const declared = this.mergeFields.get(table)?.get(field);
      if (declared === undefined)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `${table}.${field} is not an embedded merge field`,
        );
      if (!(await this.current(table, id))) {
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${id}`);
      }
      const effect = this.intentEffects[this.index];
      if (effect === undefined || effect.intent.op !== "merge") {
        throw refused("Missing, reordered, or mismatched merge effect.");
      }
      if (declared.kind === "set") memberCheck(declared.member, effect.payload, table, id);
      await this.consume(declared.kind, table, id, field, {
        op: "merge",
        updateHash: effect.hash,
      });
    }
  }

  finish(): void {
    if (
      this.index !== this.intentEffects.length ||
      this.initialized !== this.initializerEffects.length
    ) {
      throw refused("Mutation did not consume every carried merge effect.");
    }
  }

  private hosted(effect: MergeEffect): MergeEffect {
    const rowId = this.rowBindings.get(effect.rowId);
    return rowId === undefined ? effect : { ...effect, rowId };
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

  private async consume(
    kind: EmbeddedMergeKind,
    table: string,
    id: string,
    field: string,
    intent: MergeEffect["intent"],
    seed?: unknown,
  ): Promise<void> {
    const effect = this.intentEffects[this.index++];
    if (
      !effect ||
      effect.kind !== kind ||
      effect.table !== table ||
      effect.field !== field ||
      !this.bindRow(effect, table, id)
    ) {
      throw refused("Missing, reordered, or mismatched merge effect.");
    }
    const carried = "seed" in effect.intent ? effect.intent.seed : undefined;
    const authorized = carried === undefined || seed === undefined ? intent : { ...intent, seed };
    if (canonicalJson(effect.intent) !== canonicalJson(authorized)) {
      throw refused("merge effect intent does not match the application-authorized operation.");
    }
    if (
      effect.effectId.length === 0 ||
      effect.payload.byteLength === 0 ||
      effect.hash !== (await bytesHash(effect.payload))
    ) {
      throw refused("merge effect identity or causal bytes are invalid.");
    }
    this.operated.add(`${table}\u0000${id}\u0000${field}`);
    await this.capture.writeMerge(this.hosted(effect));
  }

  private async current(table: string, id: string): Promise<Record<string, unknown> | null> {
    return this.capture.visible(table, id);
  }

  writer(): GenericDatabaseWriter<GenericDataModel> & MergeIntentWriter {
    return Object.assign(this.capture, {
      count: {
        add: async (table: string, id: string, field: string, delta: number) => {
          assertIntentField(table, field, "count", this.mergeFields.get(table)?.get(field)?.kind);
          assertFiniteDelta(table, field, delta);
          const row = await this.current(table, id);
          const decision = validateCountAdd(table, id, field, row, delta);
          if (!decision.consume) return;
          await this.consume(
            "count",
            table,
            id,
            field,
            { op: "add", delta },
            fieldValue(row, field) ?? 0,
          );
        },
      },
      field: Object.assign(
        (table: string, id: string, field: string): Editor => {
          const kind = this.mergeFields.get(table)?.get(field)?.kind;
          if (kind === undefined)
            throw hostedError(
              "EMBEDDED_INVALID_ARGUMENT",
              `${table}.${field} is not an embedded merge field`,
            );
          const key = JSON.stringify([table, id, field]);
          const existing = this.edits.get(key);
          if (existing !== undefined) return existing.editor;
          const editor = new Editor(kind);
          this.edits.set(key, { table, id, field, editor });
          return editor;
        },
        {
          merge: async (
            table: string,
            id: string,
            field: string,
            change: { update: ArrayBuffer },
          ) => {
            const declared = this.mergeFields.get(table)?.get(field);
            if (declared === undefined)
              throw hostedError(
                "EMBEDDED_INVALID_ARGUMENT",
                `${table}.${field} is not an embedded merge field`,
              );
            const kind = declared.kind;
            if (declared.kind === "set") memberCheck(declared.member, change.update, table, id);
            if (!(await this.current(table, id))) {
              throw hostedError(
                "EMBEDDED_INVALID_ARGUMENT",
                `field.merge: document not found: ${id}`,
              );
            }
            const effect = this.intentEffects[this.index];
            if (effect === undefined || !bytesEqual(effect.payload, change.update)) {
              throw refused("Update bytes do not match the carried merge effect.");
            }
            // The carried hash is the update's: the bytes matched it here, and the component
            // verifies it against the payload before anything is written.
            await this.consume(kind, table, id, field, { op: "merge", updateHash: effect.hash });
          },
          author: (): never => {
            throw new ConvexError({
              code: "EMBEDDED_UNSUPPORTED",
              message:
                "field.author authors as the hosted writer, so it runs only in server code a device did not call; a device authors through its field handle.",
            });
          },
        },
      ),
      set: {
        add: async (table: string, id: string, field: string, value: unknown) => {
          assertIntentField(table, field, "set", this.mergeFields.get(table)?.get(field)?.kind);
          const members = validateSetField(
            "set.add",
            table,
            id,
            field,
            await this.current(table, id),
          );
          await this.consume("set", table, id, field, { op: "add", value }, members);
        },
        delete: async (table: string, id: string, field: string, value: unknown) => {
          assertIntentField(table, field, "set", this.mergeFields.get(table)?.get(field)?.kind);
          const members = validateSetField(
            "set.delete",
            table,
            id,
            field,
            await this.current(table, id),
          );
          await this.consume("set", table, id, field, { op: "delete", value }, members);
        },
      },
      text: {
        splice: async (
          table: string,
          id: string,
          field: string,
          change: { delete: number; index: number; insert: string },
        ) => {
          assertIntentField(table, field, "text", this.mergeFields.get(table)?.get(field)?.kind);
          const source = validateTextSplice(
            table,
            id,
            field,
            await this.current(table, id),
            change,
          );
          await this.consume(
            "text",
            table,
            id,
            field,
            { op: "splice", ...textSpliceIntent(source, change) },
            source,
          );
        },
      },
    });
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

function bytesEqual(left: ArrayBuffer, right: ArrayBuffer): boolean {
  const a = new Uint8Array(left);
  const b = new Uint8Array(right);
  if (a.byteLength !== b.byteLength) return false;
  for (let index = 0; index < a.byteLength; index += 1) {
    if (a[index] !== b[index]) return false;
  }
  return true;
}
