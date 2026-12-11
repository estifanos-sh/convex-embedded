import path from "node:path";
import type { Rendered } from "../../../../docs/spec/runtime/bundler.yaml";

/** {@link Rendered} */
export class VirtualId {
  constructor(readonly prefix: string) {}

  encode(file: string): string {
    return `${this.prefix}${Buffer.from(path.resolve(file), "utf8").toString("base64url")}`;
  }

  /** {@link Rendered} */
  decode(id: string): string | undefined {
    if (!id.startsWith(this.prefix)) return undefined;
    const encoded = id.slice(this.prefix.length);
    try {
      const decoded = Buffer.from(encoded, "base64url").toString("utf8");
      return path.isAbsolute(decoded) ? path.normalize(decoded) : undefined;
    } catch {
      return undefined;
    }
  }
}
