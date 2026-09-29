import { EmbeddedInvalidArgumentError } from "../lib/error";
import { inadmissible } from "./inadmissible";
import type { ContainerRef, FieldValue, Identity, ScalarRun } from "./binding";
import type { Editor, EditorRoot } from "./editor";
import { Update, type Frame } from "./frame";
import { compareBytes } from "./identity";
import type { AuthoredOperation, ContainerKind } from "./operation";
import { Token, type Scope, type TokenKind } from "./token";
import type { MergeValue } from "./value";

const GROUP_BYTES = 24;
const OPERATION_BYTES = 25;
const KINDS: readonly ContainerKind[] = ["cell", "count", "set", "map", "sequence", "text", "tree"];
const utf8 = new TextDecoder("utf-8", { fatal: true });

type Target<K extends ContainerKind> = ContainerRef<unknown, K> | EditorRoot;
type Id = Identity<unknown, never>;
type Made = Map<number, unknown>;

/**
 * The edits a refused group made, authored again through its field's editor as part of the one
 * fresh group the mutation commits. Only the operations travel: the old group's bytes, identity,
 * context and requirements are never offered again, so admission judges the new group on the
 * field as it stands now. A target or anchor the old group minted names what the new group mints
 * in its place; any other names the field's own identity, which the editor refuses typed once it
 * left the field or its epoch.
 */
export class Recovery {
  constructor(private readonly editor: Editor) {}

  /**
   * Authors every operation of every group `bytes` holds, in the order they were authored. A
   * group of an epoch the field has since left is refused `foreignEpoch`: a restore replaced what
   * it was written against. The mutation then throws, so nothing it staged is authored.
   */
  async author(bytes: ArrayBuffer): Promise<void> {
    for (const frame of Update.decode(new Uint8Array(bytes)).frames) {
      const made: Made = new Map();
      for (const [ordinal, operation] of frame.operations.entries()) {
        made.set(ordinal, await this.#operation(frame, made, operation));
        const epoch = this.editor.scope?.scope.epoch;
        if (epoch !== undefined && epoch !== frame.epoch) throw inadmissible("foreignEpoch");
      }
    }
  }

  #operation(frame: Frame, made: Made, operation: AuthoredOperation): Promise<unknown> {
    const editor = this.editor;
    const value = (input: MergeValue) => this.#value(frame, made, input);
    const id = (raw: Uint8Array, kind: TokenKind) => this.#identity(frame, made, raw, kind);
    switch (operation.type) {
      case "containerCreate": {
        const kind = KINDS[operation.kind];
        if (kind === undefined) throw refused("a container of no known kind");
        return editor[kind]();
      }
      case "groupVisibilityAssign":
        return editor.group.visibility.assign({
          targetGroupId: Token.group(scope(frame), operation.groupId),
          visible: operation.visible,
        });
      case "cellAssign":
        return editor.cell.assign({
          target: this.#target(frame, made, operation.address, "cell"),
          value: value(operation.value),
        });
      case "countAdd":
        return editor.count.add({
          target: this.#target(frame, made, operation.address, "count"),
          delta: operation.delta,
        });
      case "setAdd":
        return editor.set.add({
          target: this.#target(frame, made, operation.address, "set"),
          value: value(operation.value),
        });
      case "setRetract":
        return editor.set.retract({
          target: this.#target(frame, made, operation.address, "set"),
          value: value(operation.value),
        });
      case "mapAssign":
        return editor.map.assign({
          target: this.#target(frame, made, operation.address, "map"),
          key: utf8.decode(operation.key),
          value: value(operation.value),
        });
      case "mapRetract":
        return editor.map.retract({
          target: this.#target(frame, made, operation.address, "map"),
          key: utf8.decode(operation.key),
        });
      case "textInsert":
        return editor.text.insert({
          target: this.#target(frame, made, operation.address, "text"),
          at:
            operation.after === null
              ? { type: "start" }
              : { type: "after", anchor: this.#scalar(frame, made, operation.after) },
          text: utf8.decode(operation.text),
        });
      case "textRetract":
        return editor.text.retract({
          target: this.#target(frame, made, operation.address, "text"),
          scalars: this.#runs(frame, made, operation.scalarIds),
        });
      case "textMarkAssign":
        return editor.text.mark.assign({
          target: this.#target(frame, made, operation.address, "text"),
          scalars: this.#runs(frame, made, operation.scalarIds),
          key: utf8.decode(operation.key),
          value: value(operation.value),
          affinity: affinity(operation.affinity),
        });
      case "textMarkRetract":
        return editor.text.mark.retract({
          target: this.#target(frame, made, operation.address, "text"),
          scalars: this.#runs(frame, made, operation.scalarIds),
          key: utf8.decode(operation.key),
          affinity: affinity(operation.affinity),
        });
      case "sequenceInsert":
        return editor.sequence.insert({
          target: this.#target(frame, made, operation.address, "sequence"),
          at: this.#placement(operation.after, id),
          value: value(operation.value),
        });
      case "sequenceMove":
        return editor.sequence.move({
          target: this.#target(frame, made, operation.address, "sequence"),
          element: id(operation.elementId, "element"),
          at: this.#placement(operation.after, id),
        });
      case "sequenceRetract":
        return editor.sequence.retract({
          target: this.#target(frame, made, operation.address, "sequence"),
          element: id(operation.elementId, "element"),
        });
      case "treeInsert":
        return editor.tree.insert({
          target: this.#target(frame, made, operation.address, "tree"),
          parent: operation.parent === null ? null : id(operation.parent, "node"),
          at: this.#placement(operation.after, id),
          value: value(operation.value),
        });
      case "treeMove":
        return editor.tree.move({
          target: this.#target(frame, made, operation.address, "tree"),
          node: id(operation.nodeId, "node"),
          parent: operation.parent === null ? null : id(operation.parent, "node"),
          at: this.#placement(operation.after, id),
        });
      case "treeRetract":
        return editor.tree.retract({
          target: this.#target(frame, made, operation.address, "tree"),
          node: id(operation.nodeId, "node"),
        });
    }
  }

  #placement(after: Uint8Array | null, id: (raw: Uint8Array, kind: TokenKind) => Id) {
    return after === null
      ? { type: "start" as const }
      : { type: "after" as const, anchor: id(after, "position") };
  }

  #target<K extends ContainerKind>(
    frame: Frame,
    made: Made,
    address: Uint8Array | null,
    kind: K,
  ): Target<K> {
    if (address === null) return this.editor.root;
    const minted = own(frame, address) ? made.get(address[GROUP_BYTES] ?? -1) : undefined;
    if (minted !== undefined) {
      const ref = container(minted, kind);
      if (ref === undefined) throw refused(`a ${kind} edit of a container of another kind`);
      return ref;
    }
    return { id: Token.identity("container", scope(frame), address), kind };
  }

  /** The identity `raw` names: what this group minted for an operation of the old one, else the field's. */
  #identity(frame: Frame, made: Made, raw: Uint8Array, kind: TokenKind): Id {
    if (!own(frame, raw)) return Token.identity(kind, scope(frame), raw);
    const minted = made.get(raw[GROUP_BYTES] ?? -1);
    const named =
      kind === "position" ? field(minted, "positionId") : (field(minted, "id") ?? identity(minted));
    if (named === undefined) throw refused("an identity its own group never minted");
    return named;
  }

  #scalar(frame: Frame, made: Made, raw: Uint8Array) {
    return {
      operationId: this.#identity(frame, made, raw.subarray(0, OPERATION_BYTES), "operation"),
      scalarOffset: ((raw[OPERATION_BYTES] ?? 0) << 8) + (raw[OPERATION_BYTES + 1] ?? 0),
    };
  }

  /** Scalars as the runs a read names them in: consecutive offsets of one insertion are one run. */
  #runs(frame: Frame, made: Made, scalars: readonly Uint8Array[]): ScalarRun<unknown>[] {
    const runs: Array<{ operation: Uint8Array; scalarOffset: number; count: number }> = [];
    for (const raw of scalars) {
      const operation = raw.subarray(0, OPERATION_BYTES);
      const scalarOffset = ((raw[OPERATION_BYTES] ?? 0) << 8) + (raw[OPERATION_BYTES + 1] ?? 0);
      const last = runs.at(-1);
      if (
        last !== undefined &&
        compareBytes(last.operation, operation) === 0 &&
        last.scalarOffset + last.count === scalarOffset
      )
        last.count += 1;
      else runs.push({ operation, scalarOffset, count: 1 });
    }
    return runs.map(({ operation, scalarOffset, count }) => ({
      operationId: this.#identity(frame, made, operation, "operation"),
      scalarOffset,
      count,
    }));
  }

  #value(frame: Frame, made: Made, input: MergeValue): FieldValue<unknown> {
    switch (input.kind) {
      case "null":
        return null;
      case "boolean":
      case "string":
      case "bigint":
        return input.value;
      case "number": {
        const view = new DataView(new ArrayBuffer(8));
        view.setBigUint64(0, input.bits, false);
        return view.getFloat64(0, false);
      }
      case "bytes":
        return input.value.slice().buffer;
      case "container": {
        const minted = own(frame, input.operationId)
          ? made.get(input.operationId[GROUP_BYTES] ?? -1)
          : undefined;
        const ref = KINDS.map((kind) => container(minted, kind)).find((each) => each);
        if (ref === undefined) throw refused("a value publishing a container it did not create");
        return ref;
      }
      case "array":
        return input.items.map((item) => this.#value(frame, made, item));
      case "object":
        return Object.fromEntries(
          input.entries.map((entry) => [entry.key, this.#value(frame, made, entry.value)]),
        );
    }
  }
}

function scope(frame: Frame): Scope {
  return { lineage: frame.lineage, epoch: frame.epoch };
}

/** Whether `raw` names an operation of `frame`'s own group. */
function own(frame: Frame, raw: Uint8Array): boolean {
  return (
    raw.length === OPERATION_BYTES &&
    compareBytes(raw.subarray(0, GROUP_BYTES), frame.groupId.subarray(0, GROUP_BYTES)) === 0
  );
}

function affinity(bits: number) {
  return {
    start: (bits & 0b10) === 0 ? ("fixed" as const) : ("expand" as const),
    end: (bits & 0b01) === 0 ? ("fixed" as const) : ("expand" as const),
  };
}

function identity(value: unknown): Id | undefined {
  if (value === null || typeof value !== "object") return undefined;
  const bytes: unknown = Reflect.get(value, "bytes");
  const key: unknown = Reflect.get(value, "key");
  return bytes instanceof ArrayBuffer && typeof key === "string" ? { bytes, key } : undefined;
}

function field(value: unknown, name: string): Id | undefined {
  return value !== null && typeof value === "object"
    ? identity(Reflect.get(value, name))
    : undefined;
}

function container<K extends ContainerKind>(
  value: unknown,
  kind: K,
): ContainerRef<unknown, K> | undefined {
  if (value === null || typeof value !== "object" || Reflect.get(value, "kind") !== kind)
    return undefined;
  const id = field(value, "id");
  return id === undefined ? undefined : { id, kind };
}

function refused(what: string): EmbeddedInvalidArgumentError {
  return new EmbeddedInvalidArgumentError(`A revision's group cannot be authored again: ${what}`);
}
