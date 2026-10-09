import { EmbeddedInvariantError } from "../lib/error";
import { u64be } from "./bytes";
import { Editor } from "./editor";
import { SEED_ACTOR, concat, unbinary } from "./identity";
import { Nested } from "./nested";
import type { Shape } from "./shape";
import { Structure } from "./structure";
import type { Scope } from "./token";

/**
 * The seed of a document a row is inserted with: the group the one shape-aware writer authors
 * over the empty document, under the reserved seed actor's first counter. The device hands its
 * plan to the store, which authors the group, and the deployment compiles the same plan to admit
 * it, so a document seeds with every nested kind it declares and both sides hold the same bytes.
 */
export class Seed {
  static readonly group: Uint8Array = concat(unbinary(SEED_ACTOR), u64be(0n));

  /** The plan seeding a document of `shape` with `value`, its identities named in `scope`. */
  static async plan(
    shape: Extract<Shape, { kind: "map" }>,
    value: unknown,
    scope: Scope,
  ): Promise<Uint8Array> {
    const editor = new Editor("doc", {
      open: () => Promise.resolve({ group: Seed.group, scope }),
      read: () =>
        Promise.reject(new EmbeddedInvariantError("An empty document holds nothing to read.")),
    });
    await new Nested(editor, new Structure({}, {}, scope)).write(shape, {}, value);
    return editor.plan();
  }
}
