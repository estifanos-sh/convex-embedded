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
  readonly #held = new Map<string, readonly { readonly name: string; readonly kind: Kind }[]>();
  readonly #viewed = new Map<string, Value>();

  constructor(private readonly installation: Pick<Installation, "kinds">) {}

  held(table: string, row: GenericDocument): Map<string, Kind> {
    let held = this.#held.get(table);
    if (held === undefined) {
      held = [...(this.installation.kinds.get(table) ?? [])].flatMap(([name, declared]) => {
        const kind = HeldKind.decode(declared);
        return kind === undefined || kind.kind === "text" ? [] : [{ name, kind }];
      });
      this.#held.set(table, held);
    }
    const out = new Map<string, Kind>();
    const embedded = Embedded.decode(row);
    for (const { name, kind } of held)
      if (Veiled.decode(row[name]) === undefined && embedded.version(name) === undefined)
        out.set(name, kind);
    return out;
  }

  read(table: string, row: GenericDocument, name: string, kind: Kind): Value {
    const field = Lineage.ref(table, typeof row._id === "string" ? row._id : "", name);
    const viewed = this.#viewed.get(field) ?? Field.fresh(field, kind, valueOf(row, name, kind));
    this.#viewed.set(field, viewed);
    return viewed;
  }
}
