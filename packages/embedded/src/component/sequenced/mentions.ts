import { Minted } from "../../lib/minted";
import { record } from "../../lib/record";
import type { Claim } from "../../../../../docs/spec/mutations/admission.yaml";
import type { Behind } from "../../../../../docs/spec/storage/ids.md";

/** {@link Behind} {@link Claim} */
export class Mentions {
  constructor(private readonly value: unknown) {}

  /** {@link Behind} */
  get minted(): Map<string, string> {
    const out = new Map<string, string>();
    const note = (text: string): void => {
      const table = Minted.owner(text);
      if (table !== undefined) out.set(text, table);
    };
    const visit = (value: unknown): void => {
      if (typeof value === "string") note(value);
      else if (Array.isArray(value)) for (const item of value) visit(item);
      else
        for (const [key, item] of Object.entries(record(value) ?? {})) {
          note(key);
          visit(item);
        }
    };
    visit(this.value);
    return out;
  }

  /** {@link Claim} */
  respell(hosted: ReadonlyMap<string, string>): unknown {
    if (hosted.size === 0) return this.value;
    const rewrite = (held: unknown): unknown => {
      if (typeof held === "string") return hosted.get(held) ?? held;
      if (Array.isArray(held)) {
        const items = held.map(rewrite);
        return items.some((item, at) => item !== held[at]) ? items : held;
      }
      const fields = record(held);
      if (fields === undefined) return held;
      let changed = false;
      const out: Record<string, unknown> = {};
      for (const [key, item] of Object.entries(fields)) {
        const next = rewrite(item);
        const name = hosted.get(key) ?? key;
        changed ||= next !== item || name !== key;
        out[name] = next;
      }
      return changed ? out : held;
    };
    return rewrite(this.value);
  }
}
