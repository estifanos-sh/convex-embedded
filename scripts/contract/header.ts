import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { ConvexError } from "convex/values";

export class Header {
  readonly #path: string;
  readonly #content: string;

  constructor(path: string, content: string) {
    this.#path = path;
    this.#content = content;
  }

  static open(root: string, target: string): Header {
    const output = execFileSync(
      "cargo",
      ["check", "-p", "mobile", "--locked", "--message-format=json"],
      { cwd: root, env: { ...process.env, CARGO_TARGET_DIR: target }, encoding: "utf8" },
    );
    const prefix = `path+${pathToFileURL(join(root, "crates/mobile")).href}#`;
    for (const line of output.split("\n")) {
      if (line.length === 0) continue;
      const item: unknown = JSON.parse(line);
      if (
        item === null ||
        typeof item !== "object" ||
        !("reason" in item) ||
        item.reason !== "build-script-executed" ||
        !("package_id" in item) ||
        typeof item.package_id !== "string" ||
        !item.package_id.startsWith(prefix) ||
        !("out_dir" in item) ||
        typeof item.out_dir !== "string"
      )
        continue;
      return new Header(
        join(root, "crates/mobile/include/convex_embedded_mobile.h"),
        readFileSync(join(item.out_dir, "convex_embedded_mobile.h"), "utf8"),
      );
    }
    throw new ConvexError({
      code: "EMBEDDED_INVARIANT",
      message: "Cargo reported no generated mobile C header.",
    });
  }

  check(): void {
    if (existsSync(this.#path) && readFileSync(this.#path, "utf8") === this.#content) return;
    throw new ConvexError({
      code: "EMBEDDED_INVARIANT",
      message: "The mobile C header drifted; run node scripts/generate.ts.",
    });
  }

  write(): string[] {
    if (existsSync(this.#path) && readFileSync(this.#path, "utf8") === this.#content) return [];
    writeFileSync(this.#path, this.#content);
    return [this.#path];
  }
}
