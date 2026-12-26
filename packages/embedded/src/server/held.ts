import type { Kind } from "../sequence/schema";
import type { Holds } from "../../../../docs/spec/fields/merge.yaml";

/** {@link Holds} */
export class HeldKind {
  static decode(this: void, kind: Kind | undefined): Kind | undefined {
    return kind?.kind === "cell" || kind?.kind === "value" ? undefined : kind;
  }
}
