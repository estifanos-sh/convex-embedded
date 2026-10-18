// Module loading inside a bundle.
import { query } from "./lib.ts";

export const dynamicImport = query(async () => {
  const lazy = await import("./lazy.ts");
  const again = await import("./lazy.ts");
  return [lazy.answer, lazy === again];
});
