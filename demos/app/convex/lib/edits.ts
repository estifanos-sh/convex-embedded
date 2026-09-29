import type { DocEditor } from "@estifanos-sh/convex-embedded/server";
import { type Infer, v } from "convex/values";

/** An identity a read handed out: opaque bytes and their key. */
export const tokenValidator = v.object({ bytes: v.bytes(), key: v.string() });

/**
 * The identity an earlier edit of the same script returned: the whole result, or one of its
 * identities (`id`, or a tree insertion's `positionId`).
 */
const refValidator = v.object({
  ref: v.number(),
  field: v.optional(v.union(v.literal("id"), v.literal("positionId"))),
});

const identityValidator = v.union(tokenValidator, refValidator);
const targetValidator = v.union(v.literal("root"), identityValidator);
const valueValidator = v.union(
  v.string(),
  v.number(),
  v.boolean(),
  v.null(),
  v.array(v.union(v.number(), v.null())),
  refValidator,
);
const scalarsValidator = v.array(
  v.object({ operationId: identityValidator, scalarOffset: v.number(), count: v.number() }),
);
const ends = v.object({ type: v.union(v.literal("start"), v.literal("end")) });
const sides = v.union(v.literal("before"), v.literal("after"));
const placementValidator = v.union(ends, v.object({ type: sides, anchor: identityValidator }));
const textAnchorValidator = v.union(
  ends,
  v.object({
    type: sides,
    anchor: v.object({ operationId: identityValidator, scalarOffset: v.number() }),
  }),
);
const affinityValidator = v.object({
  start: v.union(v.literal("fixed"), v.literal("expand")),
  end: v.union(v.literal("fixed"), v.literal("expand")),
});

/** One edit of a document field's script, named by the editor verb it runs. */
export const editValidator = v.union(
  v.object({ verb: v.union(v.literal("map"), v.literal("text"), v.literal("tree")) }),
  v.object({
    verb: v.literal("map.assign"),
    target: targetValidator,
    key: v.string(),
    value: valueValidator,
  }),
  v.object({ verb: v.literal("map.retract"), target: targetValidator, key: v.string() }),
  v.object({
    verb: v.literal("text.insert"),
    target: targetValidator,
    at: textAnchorValidator,
    text: v.string(),
  }),
  v.object({ verb: v.literal("text.retract"), target: targetValidator, scalars: scalarsValidator }),
  v.object({
    verb: v.literal("text.mark.assign"),
    target: targetValidator,
    scalars: scalarsValidator,
    key: v.string(),
    value: v.union(v.string(), v.boolean()),
    affinity: affinityValidator,
  }),
  v.object({
    verb: v.literal("text.mark.retract"),
    target: targetValidator,
    scalars: scalarsValidator,
    key: v.string(),
    affinity: affinityValidator,
  }),
  v.object({
    verb: v.literal("tree.insert"),
    target: targetValidator,
    parent: v.union(identityValidator, v.null()),
    at: placementValidator,
    value: valueValidator,
  }),
  v.object({
    verb: v.literal("tree.move"),
    target: targetValidator,
    node: identityValidator,
    parent: v.union(identityValidator, v.null()),
    at: placementValidator,
  }),
  v.object({ verb: v.literal("tree.retract"), target: targetValidator, node: identityValidator }),
);

/** What one edit returned: a created container, a placement, a text write, or an operation. */
export const editResultValidator = v.union(
  v.object({
    id: tokenValidator,
    kind: v.union(v.literal("map"), v.literal("text"), v.literal("tree")),
  }),
  v.object({ id: tokenValidator, positionId: tokenValidator }),
  v.object({ id: tokenValidator, scalarCount: v.number() }),
  tokenValidator,
);

export type Edit = Infer<typeof editValidator>;
export type EditRef = Infer<typeof refValidator>;
export type EditIdentity = Infer<typeof identityValidator>;
export type EditTarget = Infer<typeof targetValidator>;
export type EditValue = Infer<typeof valueValidator>;
export type EditResult = Infer<typeof editResultValidator>;
type Token = Infer<typeof tokenValidator>;
type Kind = "map" | "text" | "tree";
type Container<K extends Kind> = { readonly id: Token; readonly kind: K };

/**
 * A script of edits run in order through one document field's editor, as one group: each
 * edit names the identities it acts on either as tokens a read handed out or as refs to what an
 * earlier edit of the script returned, so a script built without a round trip can create a
 * container and write into it, or insert a block and anchor the next one after it.
 */
export class Script {
  readonly #results: EditResult[] = [];

  readonly #editor: DocEditor;

  constructor(editor: DocEditor) {
    this.#editor = editor;
  }

  async run(edits: readonly Edit[]): Promise<EditResult[]> {
    for (const edit of edits) this.#results.push(await this.#edit(edit));
    return this.#results;
  }

  async #edit(edit: Edit): Promise<EditResult> {
    const editor = this.#editor;
    switch (edit.verb) {
      case "map":
        return await editor.map();
      case "text":
        return await editor.text();
      case "tree":
        return await editor.tree();
      case "map.assign":
        return await editor.map.assign({
          target: this.#target(edit.target, "map"),
          key: edit.key,
          value: this.#value(edit.value),
        });
      case "map.retract":
        return await editor.map.retract({
          target: this.#target(edit.target, "map"),
          key: edit.key,
        });
      case "text.insert":
        return await editor.text.insert({
          target: this.#target(edit.target, "text"),
          at: !("anchor" in edit.at)
            ? { type: edit.at.type }
            : {
                type: edit.at.type,
                anchor: {
                  operationId: this.#identity(edit.at.anchor.operationId),
                  scalarOffset: edit.at.anchor.scalarOffset,
                },
              },
          text: edit.text,
        });
      case "text.retract":
        return await editor.text.retract({
          target: this.#target(edit.target, "text"),
          scalars: this.#scalars(edit.scalars),
        });
      case "text.mark.assign":
        return await editor.text.mark.assign({
          target: this.#target(edit.target, "text"),
          scalars: this.#scalars(edit.scalars),
          key: edit.key,
          value: edit.value,
          affinity: edit.affinity,
        });
      case "text.mark.retract":
        return await editor.text.mark.retract({
          target: this.#target(edit.target, "text"),
          scalars: this.#scalars(edit.scalars),
          key: edit.key,
          affinity: edit.affinity,
        });
      case "tree.insert":
        return await editor.tree.insert({
          target: this.#target(edit.target, "tree"),
          parent: edit.parent === null ? null : this.#identity(edit.parent),
          at: this.#placement(edit.at),
          value: this.#value(edit.value),
        });
      case "tree.move":
        return await editor.tree.move({
          target: this.#target(edit.target, "tree"),
          node: this.#identity(edit.node),
          parent: edit.parent === null ? null : this.#identity(edit.parent),
          at: this.#placement(edit.at),
        });
      case "tree.retract":
        return await editor.tree.retract({
          target: this.#target(edit.target, "tree"),
          node: this.#identity(edit.node),
        });
    }
  }

  /** The result an earlier edit returned, as a ref names it. */
  #ref(ref: EditRef): EditResult | Token {
    const result = this.#results[ref.ref];
    if (result === undefined) throw new Error(`Edit ${ref.ref} has not run yet.`);
    if (ref.field === undefined) return result;
    const named = (result as Partial<Record<"id" | "positionId", Token>>)[ref.field];
    if (named === undefined) throw new Error(`Edit ${ref.ref} returned no ${ref.field}.`);
    return named;
  }

  #identity(identity: EditIdentity): Token {
    const resolved = "ref" in identity ? this.#ref(identity) : identity;
    if (!("bytes" in resolved)) throw new Error("An edit names an identity, not a result.");
    return resolved;
  }

  #container<K extends Kind>(identity: EditIdentity, kind: K): Container<K> {
    if ("bytes" in identity) return { id: identity, kind };
    const resolved = this.#ref(identity);
    if (!("kind" in resolved) || resolved.kind !== kind)
      throw new Error(`Edit ${identity.ref} created no ${kind}.`);
    return { id: resolved.id, kind };
  }

  #target<K extends Kind>(target: EditTarget, kind: K) {
    return target === "root" ? this.#editor.root : this.#container(target, kind);
  }

  #value(value: EditValue) {
    if (value === null || typeof value !== "object" || Array.isArray(value)) return value;
    const resolved = this.#ref(value);
    if (!("kind" in resolved)) throw new Error(`Edit ${value.ref} created no container.`);
    return resolved;
  }

  #placement(at: Infer<typeof placementValidator>) {
    return "anchor" in at
      ? { type: at.type, anchor: this.#identity(at.anchor) }
      : { type: at.type };
  }

  #scalars(scalars: Infer<typeof scalarsValidator>) {
    return scalars.map((run) => ({ ...run, operationId: this.#identity(run.operationId) }));
  }
}
