import { unbase64 } from "../../lib/base64";
import { ConvexError } from "convex/values";

import { hostedError } from "../../lib/error";
import { record } from "../../lib/record";
import { ROOT, decodeScalarText, operationText, type Frame } from "../../merge/frame";
import { operationAdmits } from "./engine";
import { compareBytes, concat } from "../../merge/identity";
import { CONTAINER_KINDS, type AuthoredOperation, type ContainerKind } from "../../merge/operation";
import { Token, type Scope, type TokenKind } from "../../merge/token";
import type { MergeValue } from "../../merge/value";

type Wire = Record<string, unknown>;

/** What a slot of the plan produced: a container, a text write, or a placement. */
type Produced =
  | { readonly type: "container"; readonly id: Uint8Array; readonly kind: ContainerKind }
  | { readonly type: "text"; readonly id: Uint8Array; readonly scalars: number }
  | { readonly type: "placement"; readonly id: Uint8Array }
  | { readonly type: "operation" };

type Family = "text" | "sequence" | "tree";

/**
 * Where the field's containers end and what precedes an item in them, as the field's order walks
 * them, rendered or not: a container is `ROOT` or its operation text, a scalar `op/offset`.
 */
export interface Anchors {
  last(container: string): Promise<string | null>;
  preceding(container: string, anchor: string, text: boolean): Promise<string | null>;
}

const encoder = new TextEncoder();

/**
 * A mutation's plan for one field, compiled into the operations a hosted group carries: the diff
 * of a value a hosted mutation patched, authored on the deployment when no device authored it.
 * Every identity the plan names is checked against the field and epoch it edits, and an
 * insertion's anchor resolves as the device engine resolves it: a container's end and the unit
 * before another are read from the field's order.
 */
export class Edit {
  readonly #slots: Produced[] = [];
  readonly #operations: AuthoredOperation[] = [];
  /** The last unit of each container and parent this plan wrote into, once known. */
  readonly #ends = new Map<string, Uint8Array | null>();
  #requirements = 0;

  private constructor(
    private readonly group: Uint8Array,
    private readonly root: ContainerKind,
    private readonly scope: Scope,
    private readonly anchors: Anchors,
    /**
     * The operations a device authored from the same plan, when this edit checks them: an anchor
     * the device read from its own order (a container's end, the unit before another) is taken
     * from them, and a mark or a move, which the deployment cannot compile, stands as carried.
     */
    private readonly carried?: readonly AuthoredOperation[],
  ) {}

  /**
   * Whether `frame` is the group `plan` authors: every operation the deployment can compile is
   * compiled from the plan and must be the carried one byte for byte, in order, and the plan's
   * requirements are the frame's in number. What the device read from its own order (a
   * container's end, the unit before another) and the marks and moves it placed are taken as
   * carried; everything else a verb names — targets, values, keys, texts, explicit anchors,
   * retractions — is the plan's.
   */
  static async verify(plan: string, frame: Frame, root: ContainerKind): Promise<boolean> {
    const carried = frame.operations;
    const scope = { lineage: frame.lineage, epoch: frame.epoch };
    const unread: Anchors = {
      last: () =>
        Promise.reject(hostedError("EMBEDDED_INVARIANT", "A checked edit reads no order.")),
      preceding: () =>
        Promise.reject(hostedError("EMBEDDED_INVARIANT", "A checked edit reads no order.")),
    };
    const edit = new Edit(frame.groupId, root, scope, unread, carried);
    try {
      await edit.#run(plan);
    } catch (error) {
      if (error instanceof ConvexError) return false;
      throw error;
    }
    return (
      edit.#requirements === frame.requirements.length &&
      edit.#operations.length === carried.length &&
      edit.#operations.every((operation, index) => {
        const arrived = carried[index];
        return arrived !== undefined && operationAdmits(operation, arrived);
      })
    );
  }

  /** The operations `plan` authors as the group `group`, its root a `root`, in `scope`. */
  static async compile(
    plan: string,
    group: Uint8Array,
    root: ContainerKind,
    scope: Scope,
    anchors: Anchors,
  ): Promise<AuthoredOperation[]> {
    const edit = new Edit(group, root, scope, anchors);
    await edit.#run(plan);
    if (edit.#requirements > 0) throw unsupported("a requirement");
    return edit.#operations;
  }

  async #run(plan: string): Promise<void> {
    const parsed = record(JSON.parse(plan));
    const commands = parsed?.commands;
    if (!Array.isArray(commands)) throw invalid("An edit's plan holds its commands.");
    const visibility = parsed?.visibility;
    if (visibility !== undefined) {
      if (commands.length > 0) throw invalid("A visibility edit is a group of its own.");
      this.#visibility(record(visibility) ?? {});
    }
    for (const command of commands) await this.#command(record(command) ?? {});
  }

  /** The carried operation this edit places next, when it checks a device's group. */
  #next(): AuthoredOperation | undefined {
    return this.carried?.[this.#operations.length];
  }

  /** The anchor the device read for the insertion this edit places next. */
  #read(): Uint8Array | null {
    const next = this.#next();
    if (next === undefined || !("after" in next))
      throw invalid("The carried group places no insertion here.");
    return next.after;
  }

  /** A mark or a move as the device placed it: the deployment cannot compile one. */
  #stood(type: AuthoredOperation["type"], what: string): Uint8Array {
    const next = this.#next();
    if (this.carried === undefined) throw unsupported(what);
    if (next?.type !== type) throw invalid("The carried group places another operation here.");
    return this.#push(next);
  }

  #visibility(command: Wire): void {
    const target = record(command.target);
    const decoded = Token.decodeGroup({
      bytes: this.#bytes(target?.bytes),
      key: this.#text(target?.key),
    });
    if (decoded === undefined) throw invalid("A visibility target is a group token.");
    this.#scoped(decoded.scope);
    if (typeof command.visible !== "boolean") throw invalid("Visibility is a boolean.");
    this.#operate({
      type: "groupVisibilityAssign",
      groupId: decoded.raw,
      visible: command.visible,
    });
  }

  async #command(command: Wire): Promise<void> {
    switch (command.type) {
      case "containerCreate": {
        const kind = CONTAINER_KINDS.find((known) => known === command.kind);
        if (kind === undefined) throw invalid("A created container names its kind.");
        const id = this.#push({ type: "containerCreate", kind: CONTAINER_KINDS.indexOf(kind) });
        this.#slots.push({ type: "container", id, kind });
        this.#ends.set(key(id, null), null);
        return;
      }
      case "cellAssign":
      case "mapAssign": {
        if (command.basis !== undefined && this.carried === undefined)
          throw unsupported("a resolution naming a basis");
        const cell = command.type === "cellAssign";
        const address = this.#target(command.target, cell ? "cell" : "map");
        const value = this.#value(command.value);
        this.#operate(
          cell
            ? { type: "cellAssign", address, value }
            : { type: "mapAssign", address, key: encoder.encode(this.#text(command.key)), value },
        );
        return;
      }
      case "mapRetract":
        this.#operate({
          type: "mapRetract",
          address: this.#target(command.target, "map"),
          key: encoder.encode(this.#text(command.key)),
        });
        return;
      case "countAdd":
        if (typeof command.delta !== "string") throw invalid("A count delta is an integer.");
        this.#operate({
          type: "countAdd",
          address: this.#target(command.target, "count"),
          delta: BigInt(command.delta),
        });
        return;
      case "setAdd":
      case "setRetract":
        this.#operate({
          type: command.type,
          address: this.#target(command.target, "set"),
          value: this.#value(command.value),
        });
        return;
      case "textInsert": {
        if (typeof command.text !== "string" || command.text.length === 0)
          throw invalid("Text insertion is empty.");
        const address = this.#target(command.target, "text");
        const at = key(address, null);
        const after = await this.#anchor(at, address, command.anchor, "text");
        const id = this.#push({
          type: "textInsert",
          address,
          after,
          text: encoder.encode(command.text),
        });
        const scalars = Array.from(command.text).length;
        this.#slots.push({ type: "text", id, scalars });
        this.#placed(at, after, scalar(id, scalars - 1));
        return;
      }
      case "textRetract":
        this.#operate({
          type: "textRetract",
          address: this.#target(command.target, "text"),
          scalarIds: this.#runs(command.scalars).sort(compareBytes),
        });
        return;
      case "sequenceInsert": {
        const address = this.#target(command.target, "sequence");
        const at = key(address, null);
        const after = await this.#anchor(at, address, command.anchor, "sequence");
        const id = this.#push({
          type: "sequenceInsert",
          address,
          after,
          value: this.#value(command.value),
        });
        this.#slots.push({ type: "placement", id });
        this.#placed(at, after, id);
        return;
      }
      case "sequenceRetract":
        this.#operate({
          type: "sequenceRetract",
          address: this.#target(command.target, "sequence"),
          elementId: this.#ref(command.element, "element"),
        });
        return;
      case "treeInsert": {
        const address = this.#target(command.target, "tree");
        const parent = command.parent === null ? null : this.#ref(command.parent, "node");
        const at = key(address, parent);
        const after = await this.#anchor(at, address, command.anchor, "tree");
        const id = this.#push({
          type: "treeInsert",
          address,
          parent,
          after,
          value: this.#value(command.value),
        });
        this.#slots.push({ type: "placement", id });
        this.#placed(at, after, id);
        return;
      }
      case "treeRetract":
        this.#operate({
          type: "treeRetract",
          address: this.#target(command.target, "tree"),
          nodeId: this.#ref(command.node, "node"),
        });
        return;
      case "textMarkAssign":
      case "textMarkRetract": {
        if (command.basis !== undefined) {
          this.#stood(command.type, "a mark naming a basis");
          this.#slots.push({ type: "operation" });
          return;
        }
        const address = this.#target(command.target, "text");
        const scalarIds = this.#runs(command.scalars).sort(compareBytes);
        const markKey = encoder.encode(this.#text(command.key));
        const affinity = bits(record(command.affinity));
        this.#operate(
          command.type === "textMarkAssign"
            ? {
                type: "textMarkAssign",
                address,
                scalarIds,
                key: markKey,
                value: this.#value(command.value),
                affinity,
              }
            : { type: "textMarkRetract", address, scalarIds, key: markKey, affinity },
        );
        return;
      }
      case "sequenceMove": {
        const address = this.#target(command.target, "sequence");
        const at = key(address, null);
        const after = await this.#anchor(at, address, command.anchor, "sequence");
        const id = this.#push({
          type: "sequenceMove",
          address,
          elementId: this.#ref(command.element, "element"),
          after,
        });
        this.#slots.push({ type: "placement", id });
        this.#placed(at, after, id);
        return;
      }
      case "treeMove": {
        const address = this.#target(command.target, "tree");
        const parent = command.parent === null ? null : this.#ref(command.parent, "node");
        const at = key(address, parent);
        const after = await this.#anchor(at, address, command.anchor, "tree");
        const id = this.#push({
          type: "treeMove",
          address,
          nodeId: this.#ref(command.node, "node"),
          parent,
          after,
        });
        this.#slots.push({ type: "placement", id });
        this.#placed(at, after, id);
        return;
      }
      default:
        if (typeof command.type === "string" && command.type.endsWith("Require")) {
          this.#requirements += 1;
          this.#slots.push({ type: "operation" });
          return;
        }
        throw invalid(`An edit's plan names no command ${String(command.type)}.`);
    }
  }

  #push(operation: AuthoredOperation): Uint8Array {
    const ordinal = this.#operations.length;
    if (ordinal > 0xff) throw invalid("An edit's plan holds too many commands.");
    this.#operations.push(operation);
    return concat(this.group, Uint8Array.of(ordinal));
  }

  #operate(operation: AuthoredOperation): void {
    this.#push(operation);
    this.#slots.push({ type: "operation" });
  }

  #slot(wire: Wire | undefined): Produced {
    const slot = wire?.slot;
    const produced = typeof slot === "number" ? this.#slots[slot] : undefined;
    if (wire?.type !== "slot" || produced === undefined)
      throw invalid("A plan reference names an earlier command.");
    return produced;
  }

  /** An identity token the plan names: of `kind`, in the field and epoch this edit writes. */
  #token(wire: unknown, kind: TokenKind): Uint8Array {
    const token = record(wire);
    const named = Token.decode({ bytes: this.#bytes(token?.bytes), key: this.#text(token?.key) });
    if (named === undefined) throw invalid("An edit names a forged identity.");
    this.#scoped(named.scope);
    if (named.kind !== kind) throw invalid(`An edit's identity is not a ${kind}.`);
    return named.raw;
  }

  #scoped(scope: Scope): void {
    if (compareBytes(scope.lineage, this.scope.lineage) !== 0)
      throw invalid("An edit names an identity of another field: scopeMismatch.");
    if (scope.epoch !== this.scope.epoch)
      throw invalid("An edit names an identity of another epoch: staleEpoch.");
  }

  /** The container a command addresses: `null` for the root. */
  #target(wire: unknown, kind: ContainerKind): Uint8Array | null {
    const target = record(wire);
    if (target?.type === "root") {
      if (this.root !== kind) throw invalid(`The root is a ${this.root}, not a ${kind}.`);
      return null;
    }
    if (target?.type === "external") return this.#token(target.token, "container");
    const produced = this.#slot(target);
    if (produced.type !== "container" || produced.kind !== kind)
      throw invalid(`A plan reference is not a ${kind} container.`);
    return produced.id;
  }

  /** An element or node the plan names: one it placed, or one a token names. */
  #ref(wire: unknown, kind: "element" | "node"): Uint8Array {
    const ref = record(wire);
    if (ref?.type === "external") return this.#token(ref.token, kind);
    const produced = this.#slot(ref);
    if (produced.type !== "placement") throw invalid(`A plan reference is not a ${kind}.`);
    return produced.id;
  }

  /** A text selection's scalars: runs of writes this plan made, or of writes a token names. */
  #runs(wire: unknown): Uint8Array[] {
    if (!Array.isArray(wire) || wire.length === 0) throw invalid("A text selection is empty.");
    return wire.flatMap((entry) => {
      const run = record(entry);
      const count = run?.count;
      if (typeof count !== "number" || !Number.isSafeInteger(count) || count < 1)
        throw invalid("A scalar run counts its scalars.");
      const first = this.#scalar(run?.ref);
      const offset = offsetOf(first);
      return Array.from({ length: count }, (_, at) => scalar(first, offset + at));
    });
  }

  /** One scalar the plan names: of a write it made, or of one a token names. */
  #scalar(wire: unknown): Uint8Array {
    const ref = record(wire);
    const selector = ref?.type === "externalScalar" ? record(ref.selector) : ref;
    const offset = selector?.scalarOffset;
    if (
      typeof offset !== "number" ||
      !Number.isSafeInteger(offset) ||
      offset < 0 ||
      offset > 32_767
    )
      throw invalid("A scalar selector names its offset.");
    if (ref?.type === "externalScalar")
      return scalar(this.#token(selector?.operationId, "operation"), offset);
    const produced = this.#slot(ref);
    if (produced.type !== "text" || offset >= produced.scalars)
      throw invalid("A text anchor is a scalar a write holds.");
    return scalar(produced.id, offset);
  }

  /** A placement an anchor names: one this plan made, or one a position token names. */
  #placement(wire: unknown): Uint8Array {
    const ref = record(wire);
    if (ref?.type === "external") return this.#token(ref.token, "position");
    const produced = this.#slot(ref);
    if (produced.type !== "placement") throw invalid("A placement anchor is a placement.");
    return produced.id;
  }

  /**
   * The unit an insertion lands after: `null` for the start, the container's last unit for its
   * end, a named unit for `after`, and the unit walked just before a named one for `before`.
   */
  async #anchor(
    at: string,
    address: Uint8Array | null,
    wire: unknown,
    family: Family,
  ): Promise<Uint8Array | null> {
    const anchor = record(wire);
    const container = address === null ? ROOT : operationText(address);
    const end = await this.#end(at, container, family, anchor?.type === "end");
    if (anchor?.type === "start") return null;
    if (anchor?.type === "end") return end;
    const text = family === "text";
    const named = text ? this.#scalar(anchor?.ref) : this.#placement(anchor?.ref);
    if (anchor?.type === "after") return named;
    if (anchor?.type !== "before") throw invalid("An anchor is start, end, before or after.");
    if (this.carried !== undefined) return this.#read();
    if (family === "tree") throw unsupported("an insertion before a tree node");
    if (compareBytes(named.subarray(0, 24), this.group) === 0) {
      if (text && offsetOf(named) > 0) return scalar(named, offsetOf(named) - 1);
      throw unsupported("an insertion before an item the same edit placed");
    }
    const spelled = text
      ? `${operationText(named.subarray(0, 25))}/${offsetOf(named)}`
      : operationText(named);
    const found = await this.anchors.preceding(container, spelled, text);
    return found === null ? null : unit(found, text);
  }

  /**
   * The container's last unit, read from the field's order the first time an insertion lands in
   * it and kept as the plan writes. A tree's is read only for an insertion at its end.
   */
  async #end(
    at: string,
    container: string,
    family: Family,
    needed: boolean,
  ): Promise<Uint8Array | null> {
    if (!this.#ends.has(at)) {
      if (this.carried !== undefined) {
        if (!needed) return null;
        this.#ends.set(at, this.#read());
        return this.#ends.get(at) ?? null;
      }
      if (family === "tree") {
        if (needed) throw unsupported("the end of a tree the edit did not create");
        return null;
      }
      const last = await this.anchors.last(container);
      this.#ends.set(at, last === null ? null : unit(last, family === "text"));
    }
    return this.#ends.get(at) ?? null;
  }

  /**
   * Records `last` as the container's last unit when it lands after the one that was: an item
   * placed after any other stands before that one's successors, so the end moves only then.
   */
  #placed(at: string, after: Uint8Array | null, last: Uint8Array): void {
    if (!this.#ends.has(at)) return;
    const known = this.#ends.get(at) ?? null;
    if (known === null ? after === null : after !== null && compareBytes(known, after) === 0)
      this.#ends.set(at, last);
  }

  #text(value: unknown): string {
    if (typeof value !== "string") throw invalid("A key is a string.");
    return value;
  }

  #bytes(value: unknown): ArrayBuffer {
    if (typeof value === "string") return unbase64(value).buffer;
    if (Array.isArray(value) && value.every((byte) => typeof byte === "number"))
      return Uint8Array.from(value).buffer;
    throw invalid("An identity's bytes are bytes.");
  }

  #value(wire: unknown): MergeValue {
    const value = record(wire);
    switch (value?.type) {
      case "null":
        return { kind: "null" };
      case "boolean":
        if (typeof value.value !== "boolean") break;
        return { kind: "boolean", value: value.value };
      case "string":
        if (typeof value.value !== "string") break;
        return { kind: "string", value: value.value };
      case "integer":
        if (typeof value.value !== "string") break;
        return { kind: "bigint", value: BigInt(value.value) };
      case "float":
        if (typeof value.bits !== "string") break;
        return { kind: "number", bits: BigInt(`0x${value.bits}`) };
      case "bytes":
        if (typeof value.base64 !== "string") break;
        return { kind: "bytes", value: unbase64(value.base64) };
      case "array":
        if (!Array.isArray(value.items)) break;
        return { kind: "array", items: value.items.map((item) => this.#value(item)) };
      case "object": {
        if (!Array.isArray(value.entries)) break;
        const entries = value.entries.map((entry) => {
          const fields = record(entry) ?? {};
          return { key: this.#text(fields.key), value: this.#value(fields.value) };
        });
        entries.sort((left, right) =>
          compareBytes(encoder.encode(left.key), encoder.encode(right.key)),
        );
        return { kind: "object", entries };
      }
      case "container": {
        const ref = record(value.ref);
        if (ref?.type === "external")
          return { kind: "container", operationId: this.#token(ref.token, "container") };
        const produced = this.#slot(ref);
        if (produced.type !== "container") break;
        return { kind: "container", operationId: produced.id };
      }
    }
    throw invalid("An edit's value is not a plan value.");
  }
}

/** The order key of a container and, for a tree, a parent. */
function key(container: Uint8Array | null, parent: Uint8Array | null): string {
  const named = container === null ? ROOT : operationText(container);
  return `${named}|${parent === null ? "" : operationText(parent)}`;
}

/** The scalar `offset` of the write `operation` (the write's own id, or one of its scalars). */
function scalar(operation: Uint8Array, offset: number): Uint8Array {
  return concat(operation.subarray(0, 25), Uint8Array.of(offset >> 8, offset & 0xff));
}

function offsetOf(scalar: Uint8Array): number {
  return new DataView(scalar.buffer, scalar.byteOffset).getUint16(25);
}

/** A unit the order spells: a scalar `op/offset`, or a placement's operation text. */
function unit(spelled: string, text: boolean): Uint8Array {
  const bytes = decodeScalarText(text ? spelled : `${spelled}/0`);
  if (bytes === undefined) throw hostedError("EMBEDDED_INVARIANT", `The order holds ${spelled}.`);
  return text ? bytes : bytes.subarray(0, 25);
}

function unsupported(what: string) {
  return hostedError("EMBEDDED_UNSUPPORTED", `A mutation no device ran cannot edit ${what}.`);
}

function invalid(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}

/** A mark's boundary affinity as its operation encodes it: start in the high bit, end in the low. */
function bits(affinity: Wire | undefined): number {
  const start = affinity?.["start"];
  const end = affinity?.["end"];
  if ((start !== "fixed" && start !== "expand") || (end !== "fixed" && end !== "expand"))
    throw invalid("A mark names each boundary's affinity.");
  return (start === "expand" ? 0b10 : 0) | (end === "expand" ? 0b01 : 0);
}
