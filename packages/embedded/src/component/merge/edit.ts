import { ConvexError } from "convex/values";

import { hostedError, tokenRefused } from "../../lib/error";
import { record } from "../../lib/record";
import {
  ROOT,
  decodeOperationText,
  decodeScalarText,
  encodeScalarText,
  operationText,
  type Frame,
} from "../../merge/frame";
import { operationAdmits } from "./engine";
import { compareBytes, concat } from "../../merge/identity";
import { compareText } from "../../merge/priority";
import {
  decodeCommands,
  type Affinity,
  type Anchor,
  type Command,
  type Item,
  type Reference,
  type Run,
  type Target,
  type Token as PlanToken,
} from "../../merge/commands";
import { CONTAINER_KINDS, type AuthoredOperation, type ContainerKind } from "../../merge/operation";
import { Token, type Scope, type TokenKind } from "../../merge/token";
import { decodeMagnitude, type MergeValue } from "../../merge/value";
import { ByteReader } from "../../merge/bytes";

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
 * Every identity the plan names is checked against the field it edits, and an
 * insertion's anchor resolves as the device engine resolves it: a container's end and the unit
 * before another are read from the field's order.
 */
export class Edit {
  readonly #slots: Produced[] = [];
  readonly #operations: AuthoredOperation[] = [];
  /** The last unit of each container and parent this plan wrote into, once known. */
  readonly #ends = new Map<string, Uint8Array | null>();
  /** Each insertion into a container whose end is not read yet: its anchor and its last unit. */
  readonly #unread = new Map<string, [Uint8Array | null, Uint8Array][]>();

  private constructor(
    private readonly group: Uint8Array,
    private readonly root: ContainerKind,
    private readonly scope: Scope,
    private readonly anchors: Anchors,
  ) {}

  /**
   * Whether `frame` is the group `plan` authors: every operation, marks, moves and anchors
   * included, is compiled from the plan and must be the carried one byte for byte, in order.
   * Nothing is taken from the frame but its identity and its field. A replay's plan names every
   * anchor it places after, read from the cut its group stands on, so compiling it reads no order.
   */
  static async verify(plan: Uint8Array, frame: Frame, root: ContainerKind): Promise<boolean> {
    const unread = () =>
      Promise.reject(hostedError("EMBEDDED_INVARIANT", "A replay's plan reads no order."));
    let compiled: AuthoredOperation[];
    try {
      compiled = await Edit.compile(
        plan,
        frame.groupId,
        root,
        { lineage: frame.lineage },
        { last: unread, preceding: unread },
      );
    } catch (error) {
      if (error instanceof ConvexError && record(error.data)?.["code"] !== "EMBEDDED_INVARIANT")
        return false;
      throw error;
    }
    const carried = frame.operations;
    return (
      compiled.length === carried.length &&
      compiled.every((operation, index) => {
        const arrived = carried[index];
        return arrived !== undefined && operationAdmits(operation, arrived);
      })
    );
  }

  /** The operations `plan` authors as the group `group`, its root a `root`, in `scope`. */
  static async compile(
    plan: Uint8Array,
    group: Uint8Array,
    root: ContainerKind,
    scope: Scope,
    anchors: Anchors,
  ): Promise<AuthoredOperation[]> {
    const edit = new Edit(group, root, scope, anchors);
    for (const command of decodeCommands(plan).commands) await edit.#command(command);
    return edit.#operations;
  }

  async #command(command: Command): Promise<void> {
    switch (command.type) {
      case "containerCreate": {
        const id = this.#push({
          type: "containerCreate",
          kind: CONTAINER_KINDS.indexOf(command.kind),
        });
        this.#slots.push({ type: "container", id, kind: command.kind });
        this.#ends.set(key(id, null), null);
        return;
      }
      case "cellAssign":
        this.#operate({
          type: "cellAssign",
          address: this.#target(command.target, "cell"),
          value: this.#value(command.value),
        });
        return;
      case "mapAssign": {
        const address = this.#target(command.target, "map");
        this.#operate({
          type: "mapAssign",
          address,
          key: encoder.encode(command.key),
          value: this.#value(command.value),
        });
        return;
      }
      case "mapRetract":
        this.#operate({
          type: "mapRetract",
          address: this.#target(command.target, "map"),
          key: encoder.encode(command.key),
        });
        return;
      case "countAdd": {
        let delta: bigint;
        try {
          const reader = new ByteReader(command.delta);
          delta = decodeMagnitude(reader);
          if (reader.rest.length > 0) throw invalid("A count delta is an integer.");
        } catch {
          throw invalid("A count delta is an integer.");
        }
        this.#operate({ type: "countAdd", address: this.#target(command.target, "count"), delta });
        return;
      }
      case "setAdd":
      case "setRetract":
        this.#operate({
          type: command.type,
          address: this.#target(command.target, "set"),
          value: this.#value(command.value),
        });
        return;
      case "textInsert": {
        if (command.text.length === 0) throw invalid("Text insertion is empty.");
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
        const parent = command.parent === undefined ? null : this.#ref(command.parent, "node");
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
        this.#operate({
          type: "textMarkAssign",
          address: this.#target(command.target, "text"),
          scalarIds: this.#runs(command.scalars).sort(compareBytes),
          key: encoder.encode(command.key),
          value: this.#value(command.value),
          affinity: bits(command.affinity),
        });
        return;
      case "textMarkRetract":
        this.#operate({
          type: "textMarkRetract",
          address: this.#target(command.target, "text"),
          scalarIds: this.#runs(command.scalars).sort(compareBytes),
          key: encoder.encode(command.key),
          affinity: bits(command.affinity),
        });
        return;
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
        const parent = command.parent === undefined ? null : this.#ref(command.parent, "node");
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
      }
    }
  }

  #push(operation: AuthoredOperation): Uint8Array {
    const ordinal = this.#operations.length;
    if (ordinal > 0xff) throw invalid("An edit's plan holds too many commands.");
    this.#operations.push(operation);
    return concat(this.group, Uint8Array.of(ordinal >> 8, ordinal & 0xff));
  }

  #operate(operation: AuthoredOperation): void {
    this.#push(operation);
    this.#slots.push({ type: "operation" });
  }

  #slot(slot: number): Produced {
    const produced = this.#slots[slot];
    if (produced === undefined) throw invalid("A plan reference names an earlier command.");
    return produced;
  }

  /** An identity token the plan names: of `kind`, in the field this edit writes. */
  #token(token: PlanToken, kind: TokenKind): Uint8Array {
    const named = Token.decode({ bytes: token.bytes.slice().buffer, key: token.key });
    if (named === undefined)
      throw tokenRefused("unknownIdentity", "An edit names a forged identity.");
    this.#scoped(named.scope);
    if (named.kind !== kind)
      throw tokenRefused("wrongIdentityKind", `An edit's identity is not a ${kind}.`);
    return named.raw;
  }

  #scoped(scope: Scope): void {
    if (compareBytes(scope.lineage, this.scope.lineage) !== 0)
      throw tokenRefused("scopeMismatch", "An edit names an identity of another field.");
  }

  /** The container a command addresses: `null` for the root. */
  #target(target: Target, kind: ContainerKind): Uint8Array | null {
    if (target.type === "root") {
      if (this.root !== kind) throw invalid(`The root is a ${this.root}, not a ${kind}.`);
      return null;
    }
    if (target.type === "external") return this.#token(target.token, "container");
    const produced = this.#slot(target.slot);
    if (produced.type !== "container" || produced.kind !== kind)
      throw invalid(`A plan reference is not a ${kind} container.`);
    return produced.id;
  }

  /** An element or node the plan names: one it placed, or one a token names. */
  #ref(ref: Reference, kind: "element" | "node"): Uint8Array {
    if (ref.type === "external") return this.#token(ref.token, kind);
    const produced = ref.type === "slot" ? this.#slot(ref.slot) : undefined;
    if (produced?.type !== "placement") throw invalid(`A plan reference is not a ${kind}.`);
    return produced.id;
  }

  /** A text selection's scalars: runs of writes this plan made, or of writes a token names. */
  #runs(runs: readonly Run[]): Uint8Array[] {
    if (runs.length === 0) throw invalid("A text selection is empty.");
    return runs.flatMap((run) => {
      if (run.count < 1) throw invalid("A scalar run counts its scalars.");
      const first = this.#scalar(run.ref);
      const offset = offsetOf(first);
      return Array.from({ length: run.count }, (_, at) => scalar(first, offset + at));
    });
  }

  /** One scalar the plan names: of a write it made, or of one a token names. */
  #scalar(ref: Reference): Uint8Array {
    if (ref.type !== "scalar" && ref.type !== "externalScalar")
      throw invalid("A text anchor is a scalar a write holds.");
    if (ref.offset > 65_535) throw invalid("A scalar selector names its offset.");
    if (ref.type === "externalScalar")
      return scalar(this.#token(ref.operation, "operation"), ref.offset);
    const produced = this.#slot(ref.slot);
    if (produced.type !== "text" || ref.offset >= produced.scalars)
      throw invalid("A text anchor is a scalar a write holds.");
    return scalar(produced.id, ref.offset);
  }

  /** A placement an anchor names: one this plan made, or one a position token names. */
  #placement(ref: Reference): Uint8Array {
    if (ref.type === "external") return this.#token(ref.token, "position");
    const produced = ref.type === "slot" ? this.#slot(ref.slot) : undefined;
    if (produced?.type !== "placement") throw invalid("A placement anchor is a placement.");
    return produced.id;
  }

  /**
   * The unit an insertion lands after: `null` for the start, the container's last unit for its
   * end, a named unit for `after`, and the unit walked just before a named one for `before`.
   */
  async #anchor(
    at: string,
    address: Uint8Array | null,
    anchor: Anchor,
    family: Family,
  ): Promise<Uint8Array | null> {
    const container = address === null ? ROOT : operationText(address);
    if (anchor.type === "start") return null;
    if (anchor.type === "end") return await this.#end(at, container, family);
    const text = family === "text";
    const named = text ? this.#scalar(anchor.ref) : this.#placement(anchor.ref);
    if (anchor.type === "after") return named;
    if (family === "tree") throw unsupported("an insertion before a tree node");
    if (compareBytes(named.subarray(0, 24), this.group) === 0) {
      if (text && offsetOf(named) > 0) return scalar(named, offsetOf(named) - 1);
      throw unsupported("an insertion before an item the same edit placed");
    }
    const spelled = text ? encodeScalarText(named) : operationText(named);
    const found = await this.anchors.preceding(container, spelled, text);
    return found === null ? null : unit(found, text);
  }

  /**
   * The container's last unit, read from the field's order only when an insertion lands at its
   * end, with the plan's earlier insertions into it applied. A plan whose every anchor it names
   * itself reads no order.
   */
  async #end(at: string, container: string, family: Family): Promise<Uint8Array | null> {
    if (!this.#ends.has(at)) {
      if (family === "tree") throw unsupported("the end of a tree the edit did not create");
      const last = await this.anchors.last(container);
      this.#ends.set(at, last === null ? null : unit(last, family === "text"));
      for (const [after, placed] of this.#unread.get(at) ?? []) this.#placed(at, after, placed);
    }
    return this.#ends.get(at) ?? null;
  }

  /**
   * Records `last` as the container's last unit when it lands after the one that was: an item
   * placed after any other stands before that one's successors, so the end moves only then.
   */
  #placed(at: string, after: Uint8Array | null, last: Uint8Array): void {
    if (!this.#ends.has(at)) {
      const unread = this.#unread.get(at) ?? [];
      unread.push([after, last]);
      this.#unread.set(at, unread);
      return;
    }
    const known = this.#ends.get(at) ?? null;
    if (known === null ? after === null : after !== null && compareBytes(known, after) === 0)
      this.#ends.set(at, last);
  }

  #value(item: Item): MergeValue {
    switch (item.type) {
      case "null":
        return { kind: "null" };
      case "boolean":
        return { kind: "boolean", value: item.value };
      case "string":
        return { kind: "string", value: item.value };
      case "integer":
        return { kind: "bigint", value: item.value };
      case "float":
        return { kind: "number", bits: floatBits(item.value) };
      case "bytes":
        return { kind: "bytes", value: item.value };
      case "array":
        return { kind: "array", items: item.items.map((entry) => this.#value(entry)) };
      case "object": {
        const entries = item.entries.map((entry) => ({
          key: entry.key,
          value: this.#value(entry.value),
        }));
        entries.sort((left, right) => compareText(left.key, right.key));
        return { kind: "object", entries };
      }
      case "container": {
        if (item.ref.type === "external")
          return { kind: "container", operationId: this.#token(item.ref.token, "container") };
        const produced = item.ref.type === "slot" ? this.#slot(item.ref.slot) : undefined;
        if (produced?.type !== "container") throw invalid("An edit's value is not a plan value.");
        return { kind: "container", operationId: produced.id };
      }
    }
  }
}

/** The order key of a container and, for a tree, a parent. */
function key(container: Uint8Array | null, parent: Uint8Array | null): string {
  // Tagged, so the root's key cannot read as a container's whatever bytes an id holds.
  const named = container === null ? "r" : `c${operationText(container)}`;
  return `${named}|${parent === null ? "" : operationText(parent)}`;
}

/** The scalar `offset` of the write `operation` (the write's own id, or one of its scalars). */
function scalar(operation: Uint8Array, offset: number): Uint8Array {
  return concat(operation.subarray(0, 26), Uint8Array.of(offset >> 8, offset & 0xff));
}

function offsetOf(scalar: Uint8Array): number {
  return new DataView(scalar.buffer, scalar.byteOffset).getUint16(26);
}

/** A unit the order spells: a scalar, or a placement's operation. */
function unit(spelled: string, text: boolean): Uint8Array {
  const bytes = text ? decodeScalarText(spelled) : decodeOperationText(spelled);
  if (bytes === undefined) throw hostedError("EMBEDDED_INVARIANT", `The order holds ${spelled}.`);
  return bytes;
}

function unsupported(what: string) {
  return hostedError("EMBEDDED_UNSUPPORTED", `A mutation no device ran cannot edit ${what}.`);
}

function invalid(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}

/** A mark's boundary affinity as its operation encodes it: start in the high bit, end in the low. */
function bits(affinity: Affinity): number {
  return (affinity.start === "expand" ? 0b10 : 0) | (affinity.end === "expand" ? 0b01 : 0);
}

/** A float's bits, every NaN the one NaN a value encodes. */
function floatBits(value: number): bigint {
  if (Number.isNaN(value)) return 0x7ff8000000000000n;
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, value);
  return view.getBigUint64(0);
}
