import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import type { AudienceRead } from "./batch";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Rooted} */
export class AudienceReads<Row extends { read?: AudienceRead }> {
  constructor(readonly rows: readonly Row[]) {}

  /** {@link Rooted} */
  get bare(): Omit<Row, "read">[] {
    return this.rows.map(({ read: _read, ...row }) => row);
  }

  /** {@link Rooted} */
  within(size: number): (Row | Omit<Row, "read">)[] {
    const kept: (Row | Omit<Row, "read">)[] = [];
    let held = size;
    for (const row of this.rows) {
      const { read, ...bare } = row;
      const bytes =
        read === undefined ? 0 : DocumentSize.value([{ read }]) - DocumentSize.value([{}]);
      if (bytes > 0 && held + bytes <= LIMITS.functionArgumentBytes) {
        held += bytes;
        kept.push(row);
      } else kept.push(bare);
    }
    return kept;
  }
}
