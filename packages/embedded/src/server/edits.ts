import type { GenericDataModel, GenericMutationCtx, GenericQueryCtx } from "convex/server";

import { hostedError } from "../lib/error";
import type { ContainerRef } from "../merge/binding";
import { Editor, type EditorPort, type LocatedScalar } from "../merge/editor";
import type { ContainerKind } from "../merge/operation";
import { Token } from "../merge/token";
import type * as wire from "../merge/wire";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import { memberCheck } from "./effect";

type At = { table: string; rowId: string; field: string; kind: "count" | "doc" | "set" | "text" };

/**
 * One field as the deployment reads it for an editor: the group its hosted writer authors next,
 * and what its text renders at an index, answered by the component from the field's order.
 */
export class HostedField {
  constructor(
    private readonly ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    private readonly installation: Installation,
    private readonly at: At,
  ) {}

  /** What a query reads of one field: an editor that answers reads and edits nothing. */
  static reader(
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "runQuery">,
    installation: Installation,
    table: string,
    rowId: string,
    field: string,
  ): Editor {
    const kind = installation.mergeFields.get(table)?.get(field)?.kind;
    if (kind === undefined)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `${table}.${field} is not an embedded merge field`,
      );
    const hosted = new HostedField(ctx, installation, { table, rowId, field, kind });
    return new Editor(kind, {
      open: () =>
        Promise.reject(hostedError("EMBEDDED_INVALID_ARGUMENT", "A query edits no field.")),
      read: (request) => hosted.read(request),
    });
  }

  async open() {
    const writer = await this.ctx.runQuery(this.installation.component.protocol.writer, this.at);
    return {
      group: new Uint8Array(writer.group),
      scope: { lineage: new Uint8Array(writer.lineage), epoch: BigInt(writer.epoch) },
    };
  }

  /** A `locate` read: the only read an editor answers on the deployment. */
  async read<K extends ContainerKind, M extends wire.Method<K>>(
    request: wire.Request<unknown, K, M>,
  ): Promise<wire.Result<unknown, K, M>> {
    if (request.method !== "locate" || request.address.kind !== "text")
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `The deployment answers an editor's ${request.address.kind} ${request.method} on a device only.`,
      );
    const ref: ContainerRef<unknown> | null = request.address.ref;
    const index = (request.args as { index: bigint }).index;
    const [found, scope] = await Promise.all([
      this.ctx.runQuery(this.installation.component.protocol.locate, {
        ...this.at,
        container: ref === null ? null : { bytes: ref.id.bytes, key: ref.id.key },
        index: Number(index),
      }),
      this.open(),
    ]);
    if (found === null) return null as never;
    const scalar = new Uint8Array(found.scalar);
    const operationId = Token.identity("operation", scope.scope, scalar.subarray(0, 25));
    const scalarOffset = new DataView(scalar.buffer).getUint16(25);
    const id = Token.scalar(operationId, scalarOffset);
    const located: LocatedScalar = {
      id: Object.freeze({ ...id, operationId, scalarOffset }),
      value: found.value,
    };
    // A text `locate` answers the scalar the text renders there, as the device's reader does.
    return Object.freeze(located) as never;
  }
}

/**
 * The fields a mutation no device ran edits through `ctx.db.field`, each with its one editor.
 * When the handler returns, each edited field's plan is authored by the component as one group
 * under the field epoch's hosted writer, the group its editor named its identities by, in the
 * mutation's own transaction: it commits or rolls back with the mutation's row writes, and a
 * mutation that throws authors nothing.
 */
export class Edits {
  readonly #edits = new Map<string, { at: At; editor: Editor }>();

  constructor(
    private readonly ctx: GenericMutationCtx<GenericDataModel>,
    private readonly capture: Capture,
    private readonly installation: Installation,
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
    const at: At = { table, rowId: id, field, kind };
    const hosted = new HostedField(this.ctx, this.installation, at);
    const preview = (group: Uint8Array) => async () =>
      this.ctx.runQuery(this.installation.component.protocol.preview, {
        ...at,
        source: { plan: editor.plan(), group: group.slice().buffer },
      });
    const port: EditorPort = {
      open: async () => {
        if (this.capture.inserted(table, id))
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `field: ${table}.${field} is edited in a mutation after the one that inserts its row`,
          );
        if ((await this.capture.known(table, id)) === null)
          throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${id}`);
        const opened = await hosted.open();
        this.capture.preview(table, id, field, preview(opened.group));
        return opened;
      },
      read: (request) => hosted.read(request),
    };
    const editor = new Editor(kind, port);
    this.#edits.set(key, { at, editor });
    return editor;
  }

  /** The fields this mutation's editors edited. */
  edited(): At[] {
    return [...this.#edits.values()].flatMap(({ at, editor }) => (editor.empty ? [] : [at]));
  }

  async author(): Promise<void> {
    for (const { at, editor } of this.#edits.values()) {
      const group = editor.scope?.group;
      if (editor.empty || group === undefined) continue;
      const edited = await this.ctx.runMutation(this.installation.component.protocol.edit, {
        ...at,
        plan: editor.plan(),
        group: group.slice().buffer,
      });
      const declared = this.installation.mergeFields.get(at.table)?.get(at.field);
      if (declared?.kind === "set") memberCheck(declared.member, edited.update, at.table, at.rowId);
      await this.capture.writeMerge({ table: at.table, rowId: at.rowId });
    }
  }
}
