/** {@link Composed} */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import type { Row } from "../engine";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

export class Addressed {
  static encode(this: void, rows: readonly Row[]): Uint8Array {
    return Bytes.encode((out) => {
      out.count(rows.length);
      for (const { address, row } of rows) {
        out.count(address.length);
        for (const key of address) out.str(key);
        out.bytes(row);
      }
    });
  }

  static decode(this: void, bytes: Uint8Array): Row[] {
    return Reader.whole(bytes, (reader) =>
      reader.list(() => ({ address: reader.list(() => reader.str()), row: reader.bytes() })),
    );
  }
}
