import type { Writer } from "../../../../docs/spec/fields/ids.yaml";

/** {@link Writer} */
export class ReplicaWriter {
  static decode(this: void, input: string): string | undefined {
    return /^03[0-9a-f]{32}$/.test(input) ? input : undefined;
  }
}
