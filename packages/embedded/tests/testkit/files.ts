import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";

export async function writeFixtureFile(
  root: string,
  relative: string,
  contents: string,
): Promise<void> {
  const fullPath = path.join(root, relative);
  await mkdir(path.dirname(fullPath), { recursive: true });
  await writeFile(fullPath, contents, "utf8");
}
