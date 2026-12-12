/** {@link Passed} */
import type { Reads } from "./store";
import type { Passed } from "../../../../../docs/spec/fields/log.yaml";

export class Tabled {
  constructor(private readonly reads: Reads) {}

  async fields(table: string, after: string | undefined, limit: number): Promise<string[]> {
    const out: string[] = [];
    let at = after;
    while (out.length < limit) {
      const field = await this.reads.hostedField(table, at);
      if (field === undefined) break;
      out.push(field);
      at = field;
    }
    return out;
  }
}
