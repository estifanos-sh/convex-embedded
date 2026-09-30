import type { GenericDataModel, GenericMutationCtx, GenericQueryCtx } from "convex/server";

import { EmbeddedError, hostedError } from "../lib/error";
import type { ContainerRef } from "../merge/binding";
import { Diff } from "../merge/diff";
import { Editor, type FieldKind, type LocatedScalar } from "../merge/editor";
import { Patch } from "../merge/patch";
import { Nested } from "../merge/nested";
import { Structure } from "../merge/structure";
import { documentShape } from "../schema/shape";
import { record } from "../lib/record";
import { emptyMergeValue } from "../schema/field";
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

  /** What a query reads of one document field: an editor that answers reads and edits nothing. */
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
 * The collaborative fields a mutation no device ran writes. When the handler returns, each written
 * field's value is diffed against the field as the transaction read it and compiled into a plan
 * the component authors as one group under the field epoch's hosted writer, in the mutation's own
 * transaction: it commits or rolls back with the mutation's row writes, and a mutation that throws
 * authors nothing.
 */
export class Edits {
  readonly #edits = new Map<string, { at: At; editor: Editor }>();

  constructor(
    private readonly ctx: GenericMutationCtx<GenericDataModel>,
    private readonly capture: Capture,
    private readonly installation: Installation,
  ) {}

  /** The fields this mutation's editors edited. */
  edited(): At[] {
    return [...this.#edits.values()].flatMap(({ at, editor }) => (editor.empty ? [] : [at]));
  }

  async author(): Promise<void> {
    for (const { table, id, field, value: written } of this.capture.merged()) {
      const declared = this.installation.mergeFields.get(table)?.get(field);
      if (declared === undefined) continue;
      // The handler wrote hosted ids; the group names each row by its lineage id.
      const value = await this.capture.lineages.lineage(table, field, written);
      const at: At = { table, rowId: id, field, kind: declared.kind };
      if (declared.kind === "doc" || (declared.kind === "text" && declared.marks === true)) {
        await this.#document(at, value);
        continue;
      }
      const [read] = await this.ctx.runQuery(this.installation.component.protocol.materialize, {
        rows: [{ table, rowId: id, fields: [field] }],
      });
      const stored = record(read?.values)?.[field];
      const diff = diffed(
        declared.kind,
        stored === undefined ? emptyMergeValue(declared.kind) : stored,
        value,
      );
      if (diff.empty) continue;
      const key = JSON.stringify([table, id, field]);
      const editor = this.#edits.get(key)?.editor ?? this.#editor(at);
      this.#edits.set(key, { at, editor });
      await new Patch(editor).write(diff);
    }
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

  /** A document's write diffed against the field as the transaction reads it. */
  async #document(at: At, value: unknown): Promise<void> {
    const declared = this.installation.mergeFields.get(at.table)?.get(at.field);
    const cut = await this.ctx.runQuery(this.installation.component.protocol.cut, {
      ...at,
      indexes: [],
      ...(declared?.kind === "doc" && declared.shape !== undefined
        ? { shape: declared.shape }
        : {}),
      ...(declared?.kind === "text" && declared.marks === true
        ? { shape: { kind: "text", marks: true } }
        : {}),
    });
    const key = JSON.stringify([at.table, at.rowId, at.field]);
    const editor = this.#edits.get(key)?.editor ?? this.#editor(at);
    this.#edits.set(key, { at, editor });
    const structure = cut.structure;
    const scope = {
      lineage: new Uint8Array(structure?.lineage ?? new ArrayBuffer(0)),
      epoch: BigInt(structure?.epoch ?? 0),
    };
    const shape = documentShape(
      { mergeFields: [...(this.installation.mergeFields.get(at.table)?.values() ?? [])] },
      at.field,
    );
    const nested = new Nested(
      editor,
      new Structure(record(structure?.table) ?? {}, placements(structure?.placements), scope),
    );
    await hostedWrite(() =>
      declared?.kind === "text"
        ? nested.text(cut.value, value)
        : nested.write(shape, cut.value, value),
    );
  }

  /** An editor whose group is the field's hosted writer's next, its reads the field as it is. */
  #editor(at: At): Editor {
    const hosted = new HostedField(this.ctx, this.installation, at);
    const editor: Editor = new Editor(at.kind, {
      open: async () => {
        if (this.capture.inserted(at.table, at.rowId))
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `field: ${at.table}.${at.field} is edited in a mutation after the one that inserts its row`,
          );
        if ((await this.capture.known(at.table, at.rowId)) === null)
          throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${at.rowId}`);
        const opened = await hosted.open();
        this.capture.preview(at.table, at.rowId, at.field, async () =>
          this.ctx.runQuery(this.installation.component.protocol.preview, {
            ...at,
            source: { plan: editor.plan(), group: opened.group.slice().buffer },
          }),
        );
        return opened;
      },
      read: (request) => hosted.read(request),
    });
    return editor;
  }
}

/** A write's diff on the deployment, where a value the kind refuses is a typed hosted error. */
export function diffed(kind: FieldKind, base: unknown, written: unknown): Diff {
  try {
    return new Diff(kind, base, written);
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedError(error.code, error.message);
    throw error;
  }
}

/** A write compiled on the deployment, where a value its kind refuses is a typed hosted error. */
export async function hostedWrite(write: () => Promise<void>): Promise<void> {
  try {
    await write();
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedError(error.code, error.message);
    throw error;
  }
}

/** The placements a cut carries, element id to the placement it renders at. */
export function placements(value: unknown): Readonly<Record<string, string>> {
  const found: Record<string, string> = {};
  for (const [element, placement] of Object.entries(record(value) ?? {}))
    if (typeof placement === "string") found[element] = placement;
  return found;
}
