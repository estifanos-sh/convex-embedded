import { describe, expect, it } from "vitest";
import type { StoreSchema } from "../../src/storage/types";
import { createFunctionRegistry, type RuntimeScope } from "../../src/runtime/registry";

describe("runner function registry", () => {
  it("retries a module load after a transient rejection", async () => {
    let attempts = 0;
    const registry = createFunctionRegistry({ tables: [] } as unknown as StoreSchema, {
      mode: "active",
    });
    const scope = {
      instancePath: "root",
      modules: {
        query: async () => {
          attempts += 1;
          if (attempts === 1) throw new Error("transient load failure");
          return {
            default: {
              args: {},
              handler: () => "ready",
              kind: "query",
              placement: "replicated",
              visibility: "public",
            },
          };
        },
      },
      schema: new Map(),
    } as unknown as RuntimeScope;

    await expect(registry.resolve(scope, "query")).rejects.toThrow("transient load failure");
    await expect(registry.resolve(scope, "query")).resolves.toMatchObject({ kind: "query" });
    expect(attempts).toBe(2);
  });
});
