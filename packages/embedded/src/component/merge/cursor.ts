/**
 * A cursor on the wire is the effect's commit timestamp spelled as a fixed-width decimal, so the
 * strings a replica holds order the way the timestamps do.
 */
export class Cursor {
  static encode(this: void, cursor: bigint): string {
    return cursor.toString().padStart(20, "0");
  }

  static decode(this: void, cursor: string): bigint | undefined {
    return /^[0-9]{20}$/.test(cursor) ? BigInt(cursor) : undefined;
  }
}
