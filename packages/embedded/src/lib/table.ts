const BASE32 = "0123456789abcdefghjkmnpqrstvwxyz";

/**
 * The table numbers user tables take (convex-backend `crates/database/src/bootstrap_model/table.rs`):
 * after the 10,000 reserved for system tables, and at most `MAX_USER_TABLES` of them; a deployment
 * made before 2024 may hold user tables numbered lower.
 */
const FIRST_USER_TABLE = 10_001;
const LAST_USER_TABLE = 20_000;

/**
 * A deployment table number and the hosted ids it spells (convex-backend `crates/value/src/id_v6.rs`):
 * base32 text of the number's varint, sixteen bytes and their Fletcher-16 checksum, in one
 * canonical spelling.
 */
export class TableNumber {
  /** The shortest hosted id, a table numbered below 128. */
  static readonly SHORTEST_ID = 31;
  /** The longest hosted id, a table numbered past 2^28. */
  static readonly LONGEST_ID = 37;

  /** The table number `id` carries, or `undefined` when the text is no hosted id. */
  static decode(id: string): number | undefined {
    if (id.length < 31 || id.length > 37) return undefined;
    const bytes: number[] = [];
    let held = 0;
    let bits = 0;
    for (const char of id) {
      const digit = BASE32.indexOf(char);
      if (digit < 0) return undefined;
      held = ((held << 5) | digit) & 0xfff;
      bits += 5;
      if (bits >= 8) {
        bits -= 8;
        bytes.push((held >> bits) & 0xff);
      }
    }
    if (bits >= 5 || (held & ((1 << bits) - 1)) !== 0) return undefined;
    let table = 0;
    let at = 0;
    for (;;) {
      const byte = bytes[at];
      if (byte === undefined || at >= 5) return undefined;
      table += (byte & 0x7f) * 2 ** (7 * at);
      at += 1;
      if (byte < 0x80) break;
    }
    if (table === 0 || table > 0xffffffff || (at > 1 && bytes[at - 1] === 0)) return undefined;
    if (bytes.length !== at + 18) return undefined;
    const [low, high] = TableNumber.checksum(bytes.slice(0, at + 16));
    return bytes[at + 16] === low && bytes[at + 17] === high ? table : undefined;
  }

  /** A hosted id of table `number`, its sixteen bytes zero: what `normalizeId` tests a table by. */
  static id(number: number): string {
    const bytes = [...TableNumber.varint(number), ...Array.from({ length: 16 }, () => 0)];
    bytes.push(...TableNumber.checksum(bytes));
    let text = "";
    let held = 0;
    let bits = 0;
    for (const byte of bytes) {
      held = ((held << 8) | byte) & 0xfff;
      bits += 8;
      while (bits >= 5) {
        bits -= 5;
        text += BASE32[(held >> bits) & 0x1f];
      }
    }
    if (bits > 0) text += BASE32[(held << (5 - bits)) & 0x1f];
    return text;
  }

  /** The length of every hosted id of table `number`; the store's `hosted_id_length` agrees. */
  static length(number: number): number {
    return Math.ceil(((TableNumber.varint(number).length + 18) * 8) / 5);
  }

  /**
   * The number of the table `normalizes` admits ids of, as the deployment answers
   * `ctx.db.normalizeId`, or `undefined` when no user table number is its: the numbers nearest
   * the first user table's first, upward and downward in turn, so a table costs about twice its
   * distance from there.
   */
  static find(normalizes: (id: string) => boolean): number | undefined {
    for (let step = 0; ; step += 1) {
      const up = FIRST_USER_TABLE + step;
      const down = FIRST_USER_TABLE - 1 - step;
      if (up > LAST_USER_TABLE && down < 1) return undefined;
      if (up <= LAST_USER_TABLE && normalizes(TableNumber.id(up))) return up;
      if (down >= 1 && normalizes(TableNumber.id(down))) return down;
    }
  }

  private static varint(number: number): number[] {
    const bytes: number[] = [];
    let rest = number;
    while (rest >= 0x80) {
      bytes.push((rest % 0x80) | 0x80);
      rest = Math.floor(rest / 0x80);
    }
    bytes.push(rest);
    return bytes;
  }

  private static checksum(bytes: readonly number[]): [number, number] {
    let low = 0;
    let high = 0;
    for (const byte of bytes) {
      low = (low + byte) & 0xff;
      high = (high + low) & 0xff;
    }
    return [low, high];
  }
}
