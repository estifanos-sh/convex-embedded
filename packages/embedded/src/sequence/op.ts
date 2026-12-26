/** {@link Expected} */
import type { Value } from "convex/values";

import type { Expected } from "../../../../docs/spec/fields/ids.yaml";

export type Change =
  | { readonly kind: "insert"; readonly rank: number; readonly text: string }
  | { readonly kind: "delete"; readonly rank: number; readonly len: number }
  | {
      readonly kind: "mark";
      readonly from: number;
      readonly to: number;
      readonly key: string;
      readonly value: Value | undefined;
    };
