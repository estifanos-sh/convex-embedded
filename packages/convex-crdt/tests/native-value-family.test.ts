import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  deriveValueFamily,
  executeValueFamilyMutant,
  type ValueFamilyFixture,
} from "./support/native-value-family.js";

const fixtureUrl = new URL(
  "../../../protocol/crdt/v1/hosted/native-component.json",
  import.meta.url,
);
const raw = JSON.parse(readFileSync(fixtureUrl, "utf8")) as {
  valueAndFamilyCodec: ValueFamilyFixture;
};
const fixture = raw.valueAndFamilyCodec;

describe("native value and family codec", () => {
  it("derives exact scoped value chunks and every merge family", () => {
    const actual = deriveValueFamily(fixture);
    expect(actual.values).toEqual(fixture.valueCases.map(({ expected }) => expected));
    expect(actual.families).toEqual(fixture.familyCases.map(({ expected }) => expected));
    expect(actual.exactCounts).toEqual(
      fixture.exactCountCases.map(({ expectedBytesHex }) => expectedBytesHex),
    );
    expect(actual.splitProbe).toEqual(fixture.splitProbe.expected);
    expect(actual.textRunProbe).toEqual(fixture.textRunProbe.expected);
    expect(actual.coverageProbe).toEqual(fixture.coverageProbe.expected);
    expect(actual.winnerFallbackProbe).toEqual(fixture.winnerFallbackProbe.expected);
    expect(actual.retractionTransitions).toEqual(fixture.retractionTransitions.expected);
    expect(actual.ownerActivityTransition).toEqual(fixture.ownerActivityTransition.expected);
    expect(actual.expected).toEqual(fixture.expected);
  });

  it("kills every value family shortcut", () => {
    for (const mutant of fixture.mutants)
      expect(() => executeValueFamilyMutant(fixture, mutant.name)).toThrow(mutant.expected);
  });
});
