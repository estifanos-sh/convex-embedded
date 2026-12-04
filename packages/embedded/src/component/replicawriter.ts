import type { Writer } from "../../../../docs/spec/fields/ids.yaml";

/**
 * A replica's writer as a held call or a status read names it: the `0x03` namespace byte and its
 * 16-byte author, 34 lowercase hex digits ({@link Writer}).
 */
export class ReplicaWriter {
  static decode(this: void, input: string): string | undefined {
    return /^03[0-9a-f]{32}$/.test(input) ? input : undefined;
  }
}
