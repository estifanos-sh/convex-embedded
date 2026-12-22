import type { GenericDocument } from "convex/server";
import type { Value } from "convex/values";

import { Field } from "../component/chunked/field";
import { Lineage } from "../component/sequenced/lineage";
import type { Kind } from "../sequence/schema";
import { HeldKind } from "./held";
import { Veiled } from "./veiled";
import type { Installation } from "./installation";
import { Embedded } from "../schema/embedded";
import { valueOf } from "./settles";
import type { Hosted } from "../../../../docs/spec/fields/log.yaml";

/** {@link Hosted} */
export class Views {
  readonly #held = new Map<string, ReadonlyMap<string, Kind>>();
  readonly #viewed = new Map<string, Value>();

  constructor(private readonly installation: Pick<Installation, "kinds">) {}

  held(table: string): ReadonlyMap<string, Kind> {
    let held = this.#held.get(table);
    if (held === undefined) {
      held = new Map(
        [...(this.installation.kinds.get(table) ?? [])].flatMap(([name, declared]) => {
          const kind = HeldKind.decode(declared);
          return kind === undefined || kind.kind === "text" ? [] : [[name, kind] as const];
        }),
      );
      this.#held.set(table, held);
    }
    return held;
  }

  /** {@link Hosted} */
  static viewed(this: void, row: GenericDocument, embedded: Embedded, name: string): boolean {
    return Veiled.decode(row[name]) === undefined && embedded.version(name) === undefined;
  }

  read(table: string, row: GenericDocument, name: string, kind: Kind): Value {
    const field = Lineage.ref(table, typeof row._id === "string" ? row._id : "", name);
    const viewed = this.#viewed.get(field) ?? Field.fresh(field, kind, valueOf(row, name, kind));
    this.#viewed.set(field, viewed);
    return viewed;
  }
}
