import { ConvexError, type Infer, type ValidatorJSON } from "convex/values";
import { hostedError } from "../lib/error";
import type { GenericDataModel, GenericDatabaseWriter, GenericQueryCtx } from "convex/server";

import type { mergeEffectValidator } from "../component/model";
import { bytesHash, canonicalJson } from "../lib/hash";
import { SEED_ACTOR } from "../merge/identity";
import { Editor } from "../merge/editor";
import { MemberSchema } from "../merge/member";
import { Refusal } from "../merge/refusal";
import type { Capture } from "./capture";
import { replayFailure } from "./replay";
import type { MergeFields } from "./define";
import type { Installation } from "./installation";
import type { MergeField } from "../schema/define";
import { Frame } from "../merge/frame";
import { HostedField } from "./edits";
import { Edit } from "../component/merge/edit";
import { rootKind } from "../component/merge/engine";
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
  private readonly edits = new Map<string, Editor>();
  /** Each edited field's carried group, with the editor whose verbs must compile to it. */
  readonly #carried: { editor: Editor; frame: Frame; kind: MergeField["kind"] }[] = [];
  private readonly mergeFields: MergeFields;
  /** The first carried effect an editor found wrong: the replay fails on it, whatever the handler did. */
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

  /** Throws the carried effect an editor found wrong, if any: a protocol fault, never a rejection. */
  faulted(): void {
    if (this.#fault !== undefined) throw this.#fault;
  }

  /**
   * Every carried effect consumed; answers whether each carried group is exactly what the
   * handler's verbs compile to. A group that is not is refused unless the handler's own reads
   * moved (`mismatch`): a device's run of the same handler on what it held then authored it.
   */
  async finish(): Promise<boolean> {
    this.faulted();
    if (
      this.index !== this.intentEffects.length ||
      this.initialized !== this.initializerEffects.length
    ) {
      throw refused("Mutation did not consume every carried merge effect.");
    }
    for (const { editor, frame, kind } of this.#carried) {
      if (!(await Edit.verify(editor.plan(), frame, rootKind(kind)))) return false;
    }
    return true;
  }

  /** The refusal of a carried group the handler's verbs do not author, its reads unmoved. */
  mismatch(): ConvexError<{ code: string; message: string }> {
    return refused("A carried merge group is not the one the mutation's edits author.");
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

  /**
   * The editor of one field in the replayed mutation. Its first edit takes the next carried
   * effect, which must be this field's authored group: the group the device authored from the
   * same edits, admitted as the bytes it is. The deployment never authors it again, so the
   * identities its verbs return are the ones the device's returned, and its counters the device's.
   */
  writer(): GenericDatabaseWriter<GenericDataModel> & MergeIntentWriter {
    return Object.assign(this.capture, {
      field: (table: string, id: string, field: string) => this.editor(table, id, field),
    });
  }

  private editor(table: string, id: string, field: string): Editor {
    const declared = this.mergeFields.get(table)?.get(field);
    if (declared === undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `${table}.${field} is not an embedded merge field`,
      );
    const key = JSON.stringify([table, id, field]);
    const existing = this.edits.get(key);
    if (existing !== undefined) return existing;
    const hosted = new HostedField(this.ctx, this.installation, {
      table,
      rowId: id,
      field,
      kind: declared.kind,
    });
    const editor: Editor = new Editor(declared.kind, {
      open: () => this.open(table, id, field, declared, editor),
      read: (request) => hosted.read(request),
    });
    this.edits.set(key, editor);
    return editor;
  }

  private async open(
    table: string,
    id: string,
    field: string,
    declared: MergeField,
    editor: Editor,
  ) {
    // The device refuses these before it authors a group, so they take no carried effect.
    if (this.capture.inserted(table, id))
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `field: ${table}.${field} is edited in a mutation after the one that inserts its row`,
      );
    if ((await this.capture.known(table, id)) === null)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${id}`);
    // Taken as the edit is made, so the effects answer the editors in the order they were edited.
    const effect = this.intentEffects[this.index++];
    if (
      !effect ||
      effect.kind !== declared.kind ||
      effect.table !== table ||
      effect.field !== field ||
      effect.intent.op !== "merge" ||
      !this.bindRow(effect, table, id)
    ) {
      this.#fault ??= refused("Missing, reordered, or mismatched merge effect.");
      throw this.#fault;
    }
    return await this.opened(effect, table, id, declared, editor);
  }

  private async opened(
    effect: MergeEffect,
    table: string,
    id: string,
    declared: MergeField,
    editor: Editor,
  ) {
    if (declared.kind === "set") memberCheck(declared.member, effect.payload, table, id);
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
      throw replayFailure("EMBEDDED_INADMISSIBLE", [{ table, rowId: id }], undefined, error.code);
    }
    this.operated.add(`${table}\u0000${id}\u0000${effect.field}`);
    this.#carried.push({ editor, frame, kind: declared.kind });
    const at = { table, rowId: id, field: effect.field, kind: declared.kind };
    const payload = effect.payload;
    this.capture.preview(table, id, effect.field, async () =>
      this.ctx.runQuery(this.installation.component.protocol.preview, {
        ...at,
        source: { update: payload, operations: editor.operations },
      }),
    );
    await this.capture.writeMerge(this.hosted(effect));
    return { group: frame.groupId, scope: { lineage: frame.lineage, epoch: frame.epoch } };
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
