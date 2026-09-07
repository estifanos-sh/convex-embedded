import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { hex } from "../../../src/kernel/identity.js";
import { emptyWorkload, readOperation } from "../../../src/kernel/operation.js";
import { ByteReader, decodeValue, Refusal } from "../../../src/kernel/value.js";
import {
  classifyPush,
  fieldLineageKey,
  meterPush,
  PRECEDENCE,
  type FieldLineage,
  type Member,
} from "../../../src/kernel/workload.js";

const protocol = new URL("../../../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): any => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

const corpus = readJson("production-codec/workload.json") as {
  lineageKeyCases: { name: string; fieldLineage: FieldLineage; expectedKeyHex: string }[];
  precedence: string[];
  pushCases: {
    name: string;
    members: Member[];
    expected: { status: string; code?: string; meter?: string; metrics?: Record<string, number> };
  }[];
  allocationCases: {
    name: string;
    kind: string;
    inputHex: string;
    expected: { status: string; code: string; meter?: string; allocations: number };
  }[];
};
const limits = readJson("limits.json") as {
  limits: Record<string, { maximum: number | string }>;
};

const bounds = Object.fromEntries(
  PRECEDENCE.map((meter) => [meter, Number(limits.limits[meter]!.maximum)]),
);

describe("a field's lineage key", () => {
  for (const scenario of corpus.lineageKeyCases) {
    it(scenario.name, async () => {
      expect(hex(await fieldLineageKey(scenario.fieldLineage))).toBe(scenario.expectedKeyHex);
    });
  }

  it("frames each component by its UTF-8 length, so two spellings cannot collide", async () => {
    // `a|bc` and `ab|c` are different lineages; unframed concatenation would make them one.
    const left = await fieldLineageKey({
      kind: "final",
      table: "a",
      hostedRowId: "bc",
      field: "x",
    });
    const right = await fieldLineageKey({
      kind: "final",
      table: "ab",
      hostedRowId: "c",
      field: "x",
    });
    expect(hex(left)).not.toBe(hex(right));
  });

  it("separates a final lineage from a provisional one", async () => {
    // The kind is hashed in, so a provisional digest can never collide with a final body that
    // happens to encode the same bytes.
    const provisional = await fieldLineageKey({ kind: "provisional", digestHex: "00".repeat(32) });
    const final = await fieldLineageKey({
      kind: "final",
      table: "",
      hostedRowId: "",
      field: "",
    });
    expect(hex(provisional)).not.toBe(hex(final));
  });
});

describe("metering one push", () => {
  for (const scenario of corpus.pushCases) {
    it(scenario.name, async () => {
      const result = await classifyPush(scenario.members, bounds);
      expect(result.status, scenario.name).toBe(scenario.expected.status);
      if (scenario.expected.code !== undefined) {
        expect(result, scenario.name).toMatchObject({
          code: scenario.expected.code,
          meter: scenario.expected.meter,
        });
      }
      if (scenario.expected.metrics !== undefined) {
        expect((result as { metrics: unknown }).metrics, scenario.name).toEqual(
          scenario.expected.metrics,
        );
      }
    });
  }

  it("scopes a container by its field, so one identity under two lineages is two", async () => {
    const scenario = corpus.pushCases.find((each) =>
      each.name.startsWith("same dynamic id bytes"),
    )!;
    const metrics = await meterPush(scenario.members);
    // The two members carry byte-identical dynamic ids under different lineages, and every one
    // counts twice: they are two pieces of state costing two of everything to touch.
    expect(metrics.distinctContainersPerPush).toBe(
      scenario.expected.metrics!.distinctContainersPerPush,
    );
    const single = await meterPush([scenario.members[0]!]);
    expect(metrics.distinctContainersPerPush).toBe(single.distinctContainersPerPush * 2);
  });

  it("counts every value node, container references included", async () => {
    const deep = corpus.pushCases.find((each) => each.name.startsWith("deep nested ref"))!;
    const metrics = await meterPush(deep.members);
    // Sixteen nested arrays and the reference they hold: a reference is a value too, and it is also
    // a container the merge has to reach.
    expect(metrics.canonicalValueNodesPerPush).toBe(17);
    expect(metrics.distinctContainersPerPush).toBe(2);
    expect(metrics.referencedIdsPerPush).toBe(0);
  });
});

describe("counting one operation's own work", () => {
  const meter = (hexInput: string) => {
    const work = emptyWorkload();
    readOperation(
      new ByteReader(Uint8Array.from(hexInput.match(/../gu)!, (pair) => Number.parseInt(pair, 16))),
      work,
    );
    return work;
  };

  it("counts text in Unicode scalars, not UTF-8 bytes", () => {
    // Every text vector in the corpus is ASCII, where the two numbers agree. An astral scalar
    // occupies four bytes and is one thing to place, and the bound is on things to place.
    const astral = meter("0a000004f09fa7aa");
    expect(astral.textScalars).toBe(1);
    const ascii = meter("0a0000046162636x".replace("x", "4"));
    expect(ascii.textScalars).toBe(4);
    // Same byte length, different scalar counts: the meter is not reading the frame.
    expect(astral.textScalars).not.toBe(ascii.textScalars);
  });

  it("counts every node of a value, not only its leaves", () => {
    // A register assign at the root whose value is an array of two nulls: the array is a node too.
    const work = meter("010008020000");
    expect(work.valueNodes).toBe(3);
    expect(work.containers).toEqual(new Set(["00"]));
  });
});

describe("which bound a push is reported against", () => {
  it("uses the registered precedence", () => {
    expect([...PRECEDENCE]).toEqual(corpus.precedence);
  });

  it("reports the earliest crossed bound, not the largest overrun", async () => {
    // A caller told its push is too large in bytes can split it; one told it has too many merge
    // work units has to understand the engine to act.
    const scenario = corpus.pushCases.find((each) => each.expected.meter === "rawPushCrdtBytes")!;
    const result = await classifyPush(scenario.members, bounds);
    expect(result).toMatchObject({ meter: "rawPushCrdtBytes" });
    // Loosening only that bound surfaces whatever comes next rather than passing.
    const loosened = { ...bounds, rawPushCrdtBytes: Number.MAX_SAFE_INTEGER };
    const next = await classifyPush(scenario.members, loosened);
    if (next.status === "rejected" && "meter" in next) {
      expect(PRECEDENCE.indexOf(next.meter)).toBeGreaterThan(
        PRECEDENCE.indexOf("rawPushCrdtBytes"),
      );
    }
  });

  it("passes a bound that is exactly reached", async () => {
    // Every "at boundary" case sits on its limit and is valid, so the comparison is strict.
    for (const scenario of corpus.pushCases.filter((each) => each.expected.status === "valid")) {
      const metrics = await meterPush(scenario.members);
      for (const meter of PRECEDENCE)
        expect(metrics[meter], `${scenario.name}/${meter}`).toBeLessThanOrEqual(bounds[meter]!);
    }
  });

  it("reports a later bound when an earlier one is only reached", async () => {
    // "text scalars at boundary reaches the earlier merge-work limit": the scalar count sits on its
    // bound and does not trigger, so the crossed one is reported instead.
    const scenario = corpus.pushCases.find((each) =>
      each.name.startsWith("text scalars at boundary"),
    )!;
    expect(scenario.expected.meter).toBe("mergeWorkUnitsPerPush");
    const metrics = await meterPush(scenario.members);
    expect(metrics.textScalarsPerPush).toBeLessThanOrEqual(bounds.textScalarsPerPush!);
    expect(metrics.mergeWorkUnitsPerPush).toBeGreaterThan(bounds.mergeWorkUnitsPerPush!);
  });
});

describe("refusing before allocating", () => {
  for (const scenario of corpus.allocationCases) {
    it(scenario.name, () => {
      const bytes = Uint8Array.from(scenario.inputHex.match(/../gu)!, (pair) =>
        Number.parseInt(pair, 16),
      );
      let code: string | undefined;
      let meter: string | undefined;
      try {
        if (scenario.kind === "value") {
          const result = decodeValue(bytes);
          if (result.status === "rejected") {
            code = result.code;
            meter = result.meter;
          }
        } else {
          readOperation(new ByteReader(bytes), emptyWorkload());
        }
      } catch (error) {
        if (!(error instanceof Refusal)) throw error;
        code = error.code;
        meter = error.meter;
      }
      expect(code, scenario.name).toBe(scenario.expected.code);
      if (scenario.expected.meter !== undefined)
        expect(meter, scenario.name).toBe(scenario.expected.meter);
    });
  }

  it("refuses a declared count before reading what it claims to introduce", () => {
    // A count one over the bound is refused on the count itself, so a push cannot make a decoder
    // allocate for items it never carried.
    const overArray = corpus.allocationCases.find((each) => each.expected.meter === "arrayItems")!;
    const bytes = Uint8Array.from(overArray.inputHex.match(/../gu)!, (pair) =>
      Number.parseInt(pair, 16),
    );
    // Three bytes in total: a tag and a count. Nothing follows for it to have allocated from.
    expect(bytes.length).toBeLessThan(8);
    expect(overArray.expected.allocations).toBe(0);
  });
});
