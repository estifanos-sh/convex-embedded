import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import { hostedError } from "../lib/error";
import { Editor } from "../merge/editor";
import type { Capture } from "./capture";
import type { Embedded } from "./define";
import { memberCheck } from "./effect";

/**
 * The fields a mutation no device ran edits through `ctx.db.field`, each with its one editor. When
 * the handler returns, each edited field's plan is authored by the component as one group under
 * the field epoch's hosted writer, in the mutation's own transaction: it commits or rolls back
 * with the mutation's row writes, and a mutation that throws authors nothing.
 */
export class Edits {
  readonly #edits = new Map<string, { table: string; id: string; field: string; editor: Editor }>();

  constructor(
    private readonly ctx: GenericMutationCtx<GenericDataModel>,
    private readonly capture: Capture,
    private readonly installation: Embedded,
  ) {}

  editor(table: string, id: string, field: string): Editor {
    const kind = this.installation.mergeFields.get(table)?.get(field)?.kind;
    if (kind === undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `${table}.${field} is not an embedded merge field`,
      );
    const key = JSON.stringify([table, id, field]);
    const existing = this.#edits.get(key);
    if (existing !== undefined) return existing.editor;
    const editor = new Editor(kind);
    this.#edits.set(key, { table, id, field, editor });
    return editor;
  }

  async author(): Promise<void> {
    for (const { table, id, field, editor } of this.#edits.values()) {
      if (editor.empty) continue;
      const declared = this.installation.mergeFields.get(table)?.get(field);
      if (declared === undefined) continue;
      if ((await this.capture.visible(table, id)) === null)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${id}`);
      const edited = await this.ctx.runMutation(this.installation.component.protocol.edit, {
        table,
        rowId: id,
        field,
        kind: declared.kind,
        plan: editor.plan(),
      });
      if (declared.kind === "set") memberCheck(declared.member, edited.update, table, id);
      await this.capture.writeMerge({ table, rowId: id });
    }
  }
}
