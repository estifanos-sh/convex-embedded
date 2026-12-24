/** {@link Hold} */
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

export interface Moved {
  readonly address: string[];
  readonly holding: "chunk" | "ids" | "slots";
  readonly inc: number;
  readonly bytes: ArrayBuffer;
}

export interface Kept {
  readonly docs: readonly Moved[];
  readonly bytes: number;
}
