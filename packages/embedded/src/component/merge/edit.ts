import { unbase64 } from "../../lib/base64";
import { hostedError } from "../../lib/error";
import { record } from "../../lib/record";
import { compareBytes, concat } from "../../merge/identity";
import { CONTAINER_KINDS, type AuthoredOperation, type ContainerKind } from "../../merge/operation";
import type { MergeValue } from "../../merge/value";

type Wire = Record<string, unknown>;

/** What a slot of the plan produced: a container, a text write, or a placement. */
type Produced =
  | { readonly type: "container"; readonly id: Uint8Array; readonly kind: ContainerKind }
  | { readonly type: "text"; readonly id: Uint8Array; readonly scalars: number }
  | { readonly type: "placement"; readonly id: Uint8Array }
  | { readonly type: "operation" };

const encoder = new TextEncoder();

/**
 * A mutation's plan for one field, compiled into the operations a hosted group carries: what
 * `ctx.db.field` edits author on the deployment when no device authored them.
 *
 * A hosted job holds no identity a read handed out, so a plan compiles only what it can name
 * itself: the root and the containers, writes and placements it creates, at the start of a
 * container, after an item it wrote, or at the end of one whose end it knows (a container it
 * created, or the root text, whose last rendered scalar `end` reads). Everything else (an identity
 * from a read, a requirement, a basis, a retraction of text, a mark, a move) is
 * `EMBEDDED_UNSUPPORTED`: only a device authors it.
 */
export class Edit {
  readonly #slots: Produced[] = [];
  readonly #operations: AuthoredOperation[] = [];
  /** The last item of each container and parent this plan wrote into, where it is known. */
  readonly #ends = new Map<string, Uint8Array | null>();

  private constructor(
    private readonly group: Uint8Array,
    private readonly root: ContainerKind,
    private readonly end: () => Promise<Uint8Array | null>,
  ) {}

  /** The operations `plan` authors as the group `group`, its root a `root`. */
  static async compile(
    plan: string,
    group: Uint8Array,
    root: ContainerKind,
    end: () => Promise<Uint8Array | null>,
  ): Promise<AuthoredOperation[]> {
    const commands = record(JSON.parse(plan))?.commands;
    if (!Array.isArray(commands)) throw invalid("An edit's plan holds its commands.");
    const edit = new Edit(group, root, end);
    for (const command of commands) await edit.#command(record(command) ?? {});
    return edit.#operations;
  }

  async #command(command: Wire): Promise<void> {
    switch (command.type) {
      case "containerCreate": {
        const kind = CONTAINER_KINDS.find((known) => known === command.kind);
        if (kind === undefined) throw invalid("A created container names its kind.");
        const id = this.#push({ type: "containerCreate", kind: CONTAINER_KINDS.indexOf(kind) });
        this.#slots.push({ type: "container", id, kind });
        return;
      }
      case "cellAssign":
      case "mapAssign": {
        if (command.basis !== undefined) throw unsupported("a resolution naming a basis");
        const address = this.#target(
          command.target,
          command.type === "cellAssign" ? "cell" : "map",
        );
        const value = this.#value(command.value);
        this.#operate(
          command.type === "cellAssign"
            ? { type: "cellAssign", address, value }
            : { type: "mapAssign", address, key: encoder.encode(this.#key(command.key)), value },
        );
        return;
      }
      case "mapRetract":
        this.#operate({
          type: "mapRetract",
          address: this.#target(command.target, "map"),
          key: encoder.encode(this.#key(command.key)),
        });
        return;
      case "countAdd": {
        if (typeof command.delta !== "string") throw invalid("A count delta is an integer.");
        this.#operate({
          type: "countAdd",
          address: this.#target(command.target, "count"),
          delta: BigInt(command.delta),
        });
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
        if (typeof command.text !== "string" || command.text.length === 0)
          throw invalid("Text insertion is empty.");
        const key = this.#key(this.#targetKey(command.target));
        const address = this.#target(command.target, "text");
        const after = await this.#anchor(key, command.anchor, "scalar", address === null);
        const id = this.#push({
          type: "textInsert",
          address,
          after,
          text: encoder.encode(command.text),
        });
        const scalars = Array.from(command.text).length;
        this.#slots.push({ type: "text", id, scalars });
        this.#placed(key, after, scalar(id, scalars - 1));
        return;
      }
      case "sequenceInsert": {
        const key = this.#key(this.#targetKey(command.target));
        const address = this.#target(command.target, "sequence");
        const after = await this.#anchor(key, command.anchor, "position", false);
        const id = this.#push({
          type: "sequenceInsert",
          address,
          after,
          value: this.#value(command.value),
        });
        this.#slots.push({ type: "placement", id });
        this.#placed(key, after, id);
        return;
      }
      case "treeInsert": {
        const address = this.#target(command.target, "tree");
        const parent = command.parent === null ? null : this.#node(command.parent);
        const key = `${this.#key(this.#targetKey(command.target))}/${parent === null ? "" : String(parent)}`;
        const after = await this.#anchor(key, command.anchor, "position", false);
        const id = this.#push({
          type: "treeInsert",
          address,
          parent,
          after,
          value: this.#value(command.value),
        });
        this.#slots.push({ type: "placement", id });
        this.#placed(key, after, id);
        return;
      }
      default:
        throw unsupported(`a ${String(command.type)} command`);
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

  #slot(wire: unknown): Produced {
    const ref = record(wire);
    if (ref?.type === "external" || ref?.type === "externalScalar")
      throw unsupported("an identity a read handed out");
    const slot = ref?.slot;
    const produced = typeof slot === "number" ? this.#slots[slot] : undefined;
    if (ref?.type !== "slot" || produced === undefined)
      throw invalid("A plan reference names an earlier command.");
    return produced;
  }

  /** The container a command addresses: `null` for the root. */
  #target(wire: unknown, kind: ContainerKind): Uint8Array | null {
    if (record(wire)?.type === "root") {
      if (this.root !== kind) throw invalid(`The root is a ${this.root}, not a ${kind}.`);
      return null;
    }
    const produced = this.#slot(wire);
    if (produced.type !== "container" || produced.kind !== kind)
      throw invalid(`A plan reference is not a ${kind} container.`);
    return produced.id;
  }

  #targetKey(wire: unknown): string {
    const target = record(wire);
    return target?.type === "root" ? "root" : `slot:${String(target?.slot)}`;
  }

  #node(wire: unknown): Uint8Array {
    const produced = this.#slot(wire);
    if (produced.type !== "placement") throw invalid("A tree parent is a node.");
    return produced.id;
  }

  /**
   * The item an insertion lands after: `null` for the start, the container's last item for its
   * end, or an item this plan wrote. A text insertion anchors on a scalar; a placement on the
   * placement it follows.
   */
  async #anchor(
    key: string,
    wire: unknown,
    output: "scalar" | "position",
    root: boolean,
  ): Promise<Uint8Array | null> {
    const anchor = record(wire);
    if (!this.#ends.has(key)) this.#ends.set(key, root ? await this.end() : null);
    if (anchor?.type === "start") return null;
    if (anchor?.type === "end") return this.#ends.get(key) ?? null;
    if (anchor?.type !== "after") throw unsupported("an insertion before an item");
    const ref = record(anchor.ref);
    const produced = this.#slot(ref);
    if (output === "scalar") {
      const offset = ref?.scalarOffset;
      if (produced.type !== "text" || typeof offset !== "number" || offset >= produced.scalars)
        throw invalid("A text anchor is a scalar this plan wrote.");
      return scalar(produced.id, offset);
    }
    if (produced.type !== "placement") throw invalid("A placement anchor is a placement.");
    return produced.id;
  }

  /**
   * Records `last` as the container's last item when it lands after the one that was: an item
   * placed after any other stands before that one's successors, so the end moves only then.
   */
  #placed(key: string, after: Uint8Array | null, last: Uint8Array): void {
    const known = this.#ends.get(key) ?? null;
    if (known === null ? after === null : after !== null && compareBytes(known, after) === 0)
      this.#ends.set(key, last);
  }

  #key(value: unknown): string {
    if (typeof value !== "string") throw invalid("A map key is a string.");
    return value;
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
          return { key: this.#key(fields.key), value: this.#value(fields.value) };
        });
        entries.sort((left, right) =>
          compareBytes(encoder.encode(left.key), encoder.encode(right.key)),
        );
        return { kind: "object", entries };
      }
      case "container": {
        const produced = this.#slot(value.ref);
        if (produced.type !== "container") break;
        return { kind: "container", operationId: produced.id };
      }
      case "external":
        throw unsupported("an identity a read handed out");
    }
    throw invalid("An edit's value is not a plan value.");
  }
}

/** The scalar `offset` of the text write `operation`. */
function scalar(operation: Uint8Array, offset: number): Uint8Array {
  return concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));
}

function unsupported(what: string) {
  return hostedError(
    "EMBEDDED_UNSUPPORTED",
    `A mutation no device ran cannot edit ${what}: only a device authors it.`,
  );
}

function invalid(message: string) {
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}
