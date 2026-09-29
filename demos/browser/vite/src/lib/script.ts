import type { PlanToken as Token } from "@estifanos-sh/convex-embedded/browser";

import type {
  Edit,
  EditIdentity,
  EditRef,
  EditResult,
  EditTarget,
  EditValue,
} from "../../../../app/convex/lib/edits";

type Kind = "map" | "text" | "tree";
type Affinity = { start: "fixed" | "expand"; end: "fixed" | "expand" };
type Scalar = { readonly operationId: EditIdentity; readonly scalarOffset: number };
type ScalarRun = Scalar & { readonly count: number };
type Placement = { type: "start" | "end" } | { type: "before" | "after"; anchor: EditIdentity };
type TextAnchor = { type: "start" | "end" } | { type: "before" | "after"; anchor: Scalar };

/** A container an earlier edit of the script created, as a target or a value. */
type ScriptContainer<K extends Kind> = EditRef & { readonly kind?: K };

/** Runs an edit script as one `documents.editBody` mutation and answers what each edit returned. */
export type ScriptWrite = (edits: readonly Edit[]) => Promise<readonly EditResult[]>;

/**
 * The body edits one change makes, recorded in order for `documents.editBody` to run as one
 * group. A verb answers refs to what it will return, so a later edit of the same script targets
 * a container or anchors after a block the script itself created; once the mutation returns,
 * `resolve` turns every ref into the identity it named.
 */
export class Script {
  readonly edits: Edit[] = [];
  readonly root = "root" as const;

  readonly map: (() => ScriptContainer<"map">) & {
    assign(args: { target: EditTarget; key: string; value: EditValue }): EditRef;
    retract(args: { target: EditTarget; key: string }): EditRef;
  };
  readonly text: (() => ScriptContainer<"text">) & {
    insert(args: { target: EditTarget; at: TextAnchor; text: string }): {
      readonly id: EditRef;
      readonly scalarCount: number;
    };
    retract(args: { target: EditTarget; scalars: ScalarRun[] }): EditRef;
    readonly mark: {
      assign(args: {
        target: EditTarget;
        scalars: ScalarRun[];
        key: string;
        value: string | boolean;
        affinity: Affinity;
      }): EditRef;
      retract(args: {
        target: EditTarget;
        scalars: ScalarRun[];
        key: string;
        affinity: Affinity;
      }): EditRef;
    };
  };
  readonly tree: (() => ScriptContainer<"tree">) & {
    insert(args: {
      target: EditTarget;
      parent: EditIdentity | null;
      at: Placement;
      value: EditValue;
    }): { readonly id: EditRef; readonly positionId: EditRef };
    move(args: {
      target: EditTarget;
      node: EditIdentity;
      parent: EditIdentity | null;
      at: Placement;
    }): { readonly id: EditRef; readonly positionId: EditRef };
    retract(args: { target: EditTarget; node: EditIdentity }): EditRef;
  };

  constructor() {
    this.map = Object.assign(() => this.#push({ verb: "map" }), {
      assign: (args: { target: EditTarget; key: string; value: EditValue }) =>
        this.#push({ verb: "map.assign", ...args }),
      retract: (args: { target: EditTarget; key: string }) =>
        this.#push({ verb: "map.retract", ...args }),
    });
    this.text = Object.assign(() => this.#push({ verb: "text" }), {
      insert: (args: { target: EditTarget; at: TextAnchor; text: string }) => ({
        id: this.#push({ verb: "text.insert", ...args }, "id"),
        scalarCount: Array.from(args.text).length,
      }),
      retract: (args: { target: EditTarget; scalars: ScalarRun[] }) =>
        this.#push({ verb: "text.retract", ...args }),
      mark: {
        assign: (args: {
          target: EditTarget;
          scalars: ScalarRun[];
          key: string;
          value: string | boolean;
          affinity: Affinity;
        }) => this.#push({ verb: "text.mark.assign", ...args }),
        retract: (args: {
          target: EditTarget;
          scalars: ScalarRun[];
          key: string;
          affinity: Affinity;
        }) => this.#push({ verb: "text.mark.retract", ...args }),
      },
    });
    this.tree = Object.assign(() => this.#push({ verb: "tree" }), {
      insert: (args: {
        target: EditTarget;
        parent: EditIdentity | null;
        at: Placement;
        value: EditValue;
      }) => this.#placed({ verb: "tree.insert", ...args }),
      move: (args: {
        target: EditTarget;
        node: EditIdentity;
        parent: EditIdentity | null;
        at: Placement;
      }) => this.#placed({ verb: "tree.move", ...args }),
      retract: (args: { target: EditTarget; node: EditIdentity }) =>
        this.#push({ verb: "tree.retract", ...args }),
    });
  }

  /** Whether the script edits nothing: an empty script is never sent. */
  get empty(): boolean {
    return this.edits.length === 0;
  }

  /** `value` with every ref this script handed out replaced by the identity `results` name. */
  resolve<T>(value: T, results: readonly EditResult[]): Resolved<T> {
    const resolve = (input: unknown): unknown => {
      if (Array.isArray(input)) return input.map(resolve);
      if (input === null || typeof input !== "object" || input instanceof ArrayBuffer) return input;
      if (ref(input)) {
        const result = results[input.ref];
        if (result === undefined) throw new Error(`Edit ${input.ref} returned nothing`);
        return input.field === undefined
          ? result
          : (result as Partial<Record<"id" | "positionId", Token>>)[input.field];
      }
      return Object.fromEntries(Object.entries(input).map(([key, item]) => [key, resolve(item)]));
    };
    // Refs become the identities they name; every other value keeps its shape.
    return resolve(value) as Resolved<T>;
  }

  #push(edit: Edit, field?: EditRef["field"]): EditRef {
    // The mutation's validators take exactly an identity's bytes and key, or a ref.
    this.edits.push(plain(edit) as Edit);
    const at = this.edits.length - 1;
    return field === undefined ? { ref: at } : { ref: at, field };
  }

  #placed(edit: Edit) {
    const at = this.#push(edit).ref;
    return {
      id: { ref: at, field: "id" as const },
      positionId: { ref: at, field: "positionId" as const },
    };
  }
}

/** What a value holding refs names once the script ran: each ref, the identity it named. */
export type Resolved<T> = T extends EditRef
  ? Token
  : T extends readonly (infer Item)[]
    ? Resolved<Item>[]
    : T extends object
      ? { [Key in keyof T]: Resolved<T[Key]> }
      : T;

function ref(value: object): value is EditRef {
  return "ref" in value && typeof value.ref === "number";
}

/** `input` with every identity reduced to its bytes and key, and every ref to its fields. */
function plain(input: unknown): unknown {
  if (Array.isArray(input)) return input.map(plain);
  if (input === null || typeof input !== "object" || input instanceof ArrayBuffer) return input;
  if ("bytes" in input && input.bytes instanceof ArrayBuffer && "key" in input)
    return { bytes: input.bytes, key: input.key };
  if (ref(input))
    return input.field === undefined ? { ref: input.ref } : { ref: input.ref, field: input.field };
  return Object.fromEntries(Object.entries(input).map(([key, item]) => [key, plain(item)]));
}
