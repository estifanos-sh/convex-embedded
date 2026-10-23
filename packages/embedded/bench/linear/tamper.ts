import { record } from "../../src/lib/record";

/**
 * What the tamper breaks in each page answer the device receives:
 * - `rows`: its first changed row carried twice, which the store refuses as a protocol-integrity
 *   failure ("remote pull contains a duplicate authoritative projection", `validate_remote_pull`
 *   in `crates/storage/src/store/remote.rs`). Members are left whole: the device sends them back
 *   when it holds the page.
 * - `members`: its first member named twice, which the device sends back in the `embedded:page`
 *   hold of what it read, so the registration matches no grant the deployment signed.
 */
export type Breaks = "rows" | "members";

/**
 * A fault in the frames the deployment sends, for the `refused` and `withheld` checks alone. No
 * deployment answers so, and no value a deployment holds makes the store refuse a page or a hold
 * fail its grant, so only a fault reaches those paths. Shipped code never reaches this file.
 */
export class Tamper {
  breaks: Breaks | null = null;
  /** The frames altered. */
  tampered = 0;

  /** `text` as the device receives it. */
  frame(text: string): string {
    if (this.breaks === null) return text;
    const frame: unknown = JSON.parse(text);
    if (!this.alter(frame, this.breaks)) return text;
    this.tampered += 1;
    return JSON.stringify(frame);
  }

  /** Breaks each page answer `value` holds; whether it held one. */
  private alter(value: unknown, breaks: Breaks): boolean {
    if (Array.isArray(value)) {
      let found = false;
      for (const item of value) found = this.alter(item, breaks) || found;
      return found;
    }
    const fields = record(value);
    if (fields === undefined) return false;
    const listed = fields[breaks === "rows" ? "changes" : "members"];
    if ("pageId" in fields && Array.isArray(listed) && listed.length > 0) {
      listed.push(listed[0]);
      return true;
    }
    let found = false;
    for (const field of Object.values(fields)) found = this.alter(field, breaks) || found;
    return found;
  }
}
