/**
 * The TypeScript half of the named row's parity (`crates/bench-merge/src/merge/named.rs` writes the
 * rows): each closed row spelled against its base by the port the deployment logs with
 * (docs/spec/fields/log.yaml, Spelled) must be the bytes the Rust engine spelled and reads.
 */
import { readFileSync } from "node:fs";

import { Hex } from "../../src/lib/digest";
import { Row } from "../../src/sequence/fold/row";

interface Spelled {
  readonly row: string;
  readonly base: string | null;
  readonly named: string;
}

const decode = (text: string): Row => Row.decode(Hex.decode(text) ?? new Uint8Array());

export class NamedSpell {
  static run(path: string): boolean {
    const rows = JSON.parse(readFileSync(path, "utf8")) as readonly Spelled[];
    let parted = 0;
    for (const { row, base, named } of rows)
      if (Hex.encode(decode(row).spell(base === null ? undefined : decode(base))) !== named)
        parted += 1;
    process.stdout.write(
      `${JSON.stringify({ gate: "named rows spelled alike by both ports", rows: rows.length, parted, pass: parted === 0 })}\n`,
    );
    return parted === 0;
  }
}
