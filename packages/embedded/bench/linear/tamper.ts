import { record } from "../../src/lib/record";

/**
 * A fault in the frames the deployment sends, for the `refused` check alone. While armed, each
 * page answer the device receives carries its first changed row twice, which its store refuses
 * as a protocol-integrity failure ("remote pull contains a duplicate authoritative projection",
 * `validate_remote_pull` in `crates/storage/src/store/remote.rs`). Members are left whole: the
 * device sends them back when it holds the page. No deployment answers so, and no value a
 * deployment holds makes the store refuse a page, so only a fault reaches that path. Shipped code
 * never reaches this file.
 */
export class Tamper {
  armed = false;
  /** The frames altered. */
  tampered = 0;

  /** `text` as the device receives it. */
  frame(text: string): string {
    if (!this.armed) return text;
    const frame: unknown = JSON.parse(text);
    if (!this.alter(frame)) return text;
    this.tampered += 1;
    return JSON.stringify(frame);
  }

  /** Breaks each page answer `value` holds; whether it held one. */
  private alter(value: unknown): boolean {
    if (Array.isArray(value)) {
      let found = false;
      for (const item of value) found = this.alter(item) || found;
      return found;
    }
    const fields = record(value);
    if (fields === undefined) return false;
    const { changes } = fields;
    if ("pageId" in fields && Array.isArray(changes) && changes.length > 0) {
      changes.push(changes[0]);
      return true;
    }
    let found = false;
    for (const field of Object.values(fields)) found = this.alter(field) || found;
    return found;
  }
}
