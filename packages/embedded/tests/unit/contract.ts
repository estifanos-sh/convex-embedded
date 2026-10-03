import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { beforeAll, describe, expect, test } from "vitest";

import { CURRENT_BROWSER_COORDINATION_CONTRACT_ID } from "../../src/browser/coordinator/contract";
import {
  CURRENT_WIRE_CONTRACT_ID,
  WIRE_BLOB_CHUNK_BYTES,
  WIRE_CHECKPOINT_MAX_BYTES,
  WIRE_REPLAY_WINDOW_MS,
  WIRE_SURFACE,
} from "../../src/contract/generated";
import { BINDING_DECLARATION } from "../../src/contract/binding";
import { WIRE_DECLARATION } from "../../src/contract/declaration";
import { runtimeRequestValidator } from "../../src/server/replay";
import { CURRENT_MOBILE_BRIDGE_CONTRACT_ID } from "../../src/expo/contract";
import { defineEmbeddedSchema } from "../../src/schema";
import { defineEmbedded } from "../../src/server";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { component } from "../testkit/component";
import { Scratch } from "../testkit/scratch";

const root = resolve(import.meta.dirname, "../../../..");
const declared = JSON.stringify({ ...WIRE_DECLARATION, binding: BINDING_DECLARATION });

type Contract = "wire" | "storage" | "mobile" | "browser";
type Ids = Record<Contract, string>;

interface Declaration {
  surface: { validators: Record<string, string> } & Record<string, unknown>;
  checkpoint: { chunkBytes: number; maxBytes: number };
  replay: { windowMs: number };
  binding: { operations: Record<string, unknown> };
}

const contracts: Contract[] = ["wire", "storage", "mobile", "browser"];
const declaration = (): Declaration => JSON.parse(declared) as Declaration;

/**
 * Every variant's identities from one run of `tool contract --ids`: the compiler surfaces and the
 * drawn set's frames are read once and each declaration, written as JSON, is derived against them.
 * A cold run documents three crates and builds the drawn example, so the hook's timeout is sized
 * for that on a loaded machine.
 */
class Variants {
  readonly #declarations: string[] = [];
  #answered: Ids[] | undefined;

  of(text: string): () => Ids {
    const at = this.#declarations.push(text) - 1;
    return () => {
      const ids = this.#answered?.[at];
      if (ids === undefined) throw new Error("the contract variants have not run");
      return ids;
    };
  }

  run(): void {
    const directory = Scratch.directory("contract");
    const paths = this.#declarations.map((text, index) => {
      const path = join(directory, `${index}.json`);
      writeFileSync(path, text);
      return path;
    });
    const result = spawnSync("uv", ["run", "--quiet", "tool", "contract", "--ids", ...paths], {
      cwd: root,
      encoding: "utf8",
    });
    expect(result.stderr).toBe("");
    expect(result.status).toBe(0);
    this.#answered = JSON.parse(result.stdout) as Ids[];
  }
}

const variants = new Variants();
const baseline = variants.of(declared);

const edited = (edit: (value: Declaration) => void): string => {
  const value = declaration();
  edit(value);
  return JSON.stringify(value, null, 2);
};

const reversed = (value: unknown): unknown => {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return value;
  return Object.fromEntries(
    Object.entries(value)
      .reverse()
      .map(([key, child]) => [key, reversed(child)]),
  );
};

const inert = [
  { name: "compact formatting", text: JSON.stringify(declaration()) },
  { name: "wide indentation", text: JSON.stringify(declaration(), null, 8) },
  { name: "reordered keys", text: JSON.stringify(reversed(declaration()), null, 2) },
].map(({ name, text }) => ({ name, ids: variants.of(text) }));

const rotations = [
  {
    name: "the replay window",
    rotated: ["wire"],
    text: edited((value) => {
      value.replay.windowMs += 1;
    }),
  },
  {
    name: "a pinned transport validator",
    rotated: ["wire"],
    text: edited((value) => {
      value.surface.validators.pushReturns = `sha256:${"0".repeat(64)}`;
    }),
  },
  {
    name: "a binding operation",
    rotated: ["storage", "mobile"],
    text: edited((value) => {
      const { ["clock.read"]: _dropped, ...rest } = value.binding.operations;
      value.binding.operations = rest;
    }),
  },
].map(({ name, rotated, text }) => ({
  name,
  rotated: rotated as Contract[],
  label: rotated.join(" and "),
  ids: variants.of(text),
}));

describe("contract identities", () => {
  beforeAll(() => variants.run(), 900_000);

  test("the generated modules carry the identities the declaration yields", () => {
    expect(baseline()).toEqual({
      wire: CURRENT_WIRE_CONTRACT_ID,
      storage: CURRENT_STORAGE_BINDING_CONTRACT_ID,
      mobile: CURRENT_MOBILE_BRIDGE_CONTRACT_ID,
      browser: CURRENT_BROWSER_COORDINATION_CONTRACT_ID,
    });
    expect(new Set(Object.values(baseline())).size).toBe(contracts.length);
  });

  test.each(inert)("$name does not rotate any contract", ({ ids }) => {
    expect(ids()).toEqual(baseline());
  });

  test.each(rotations)("$name rotates only the $label contracts", ({ rotated, ids }) => {
    for (const other of contracts) {
      if (rotated.includes(other)) expect(ids()[other]).not.toBe(baseline()[other]);
      else expect(ids()[other]).toBe(baseline()[other]);
    }
  });
});

describe("the declared wire surface", () => {
  test("is what the generated module exports", () => {
    const { surface, checkpoint, replay } = declaration();
    expect(WIRE_SURFACE).toEqual(surface);
    expect(WIRE_BLOB_CHUNK_BYTES).toBe(checkpoint.chunkBytes);
    expect(WIRE_CHECKPOINT_MAX_BYTES).toBe(checkpoint.maxBytes);
    expect(WIRE_REPLAY_WINDOW_MS).toBe(replay.windowMs);
  });

  test("is served by the demo backend, one export per endpoint", async () => {
    const backend: object = await import("../../../../demos/app/convex/embedded");
    const missing = Object.values(WIRE_DECLARATION.surface.endpoints)
      .map((endpoint) => endpoint.split(":")[1] ?? endpoint)
      .filter((name) => Reflect.get(backend, name) === undefined);
    expect(missing).toEqual([]);
  });

  /**
   * The pins declare the transport shape: a validator change fails here until the declaration's pin is
   * edited, and that edit rotates the wire contract. The identity is a literal inside the
   * validators and derives from these pins, so it hashes as a placeholder.
   */
  test("pins the hosted endpoints' exported validators", () => {
    const embedded = defineEmbedded({ component: component({}), schema: defineEmbeddedSchema({}) });
    const canonical = (value: unknown): string => {
      if (value === CURRENT_WIRE_CONTRACT_ID) return JSON.stringify("$CURRENT_WIRE_CONTRACT_ID");
      if (value === null || typeof value !== "object") return JSON.stringify(value);
      if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
      return `{${Object.keys(value)
        .sort()
        .map((key) => `${JSON.stringify(key)}:${canonical(Reflect.get(value, key))}`)
        .join(",")}}`;
    };
    const digest = (text: string): string =>
      `sha256:${createHash("sha256")
        .update(canonical(JSON.parse(text)))
        .digest("hex")}`;
    // Convex attaches `exportArgs` and `exportReturns` to a registered function at runtime only.
    const exported = (endpoint: object, part: "exportArgs" | "exportReturns"): string => {
      const text: unknown = Reflect.apply(Reflect.get(endpoint, part), endpoint, []);
      if (typeof text !== "string") throw new Error(`the endpoint does not export its ${part}`);
      return digest(text);
    };
    expect({
      pageArgs: exported(embedded.page, "exportArgs"),
      pullArgs: exported(embedded.pull, "exportArgs"),
      pushArgs: exported(embedded.push, "exportArgs"),
      uploadArgs: exported(embedded.upload, "exportArgs"),
      pageReturns: exported(embedded.page, "exportReturns"),
      pullReturns: exported(embedded.pull, "exportReturns"),
      pushReturns: exported(embedded.push, "exportReturns"),
      uploadReturns: exported(embedded.upload, "exportReturns"),
    }).toEqual(declaration().surface.validators);
  });
});

/**
 * A replica built against another contract reaches each endpoint's handler, which answers it
 * `EMBEDDED_PROTOCOL_MISMATCH`: no request validator pins the contract id, which would refuse it
 * with an untyped argument error first.
 */
describe("a foreign contract is answered typed", () => {
  test("every request's runtime takes any contract id", () => {
    expect(runtimeRequestValidator.fields.contractId.kind).toBe("string");
  });
});
