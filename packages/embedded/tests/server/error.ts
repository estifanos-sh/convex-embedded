import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { defineEmbedded } from "../../src/server/define";
import { projectComponentQueryResult } from "../../src/server/query";
import { REPLAY_FIELD } from "../../src/server/replay";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { App, REPLICA } from "../testkit/app";
import { component as componentApi, protocol } from "../testkit/component";

const schema = defineEmbeddedSchema({ notes: replicatedTable({ title: v.string() }) });
const component = componentApi({ protocol: { pull: protocol("pull") } });

describe("deployment errors carry their code", () => {
  test("input a caller passes that the API refuses is EMBEDDED_INVALID_ARGUMENT", async () => {
    const app = new App();
    await expect(
      app.page("u", {
        kind: "open",
        replicaId: REPLICA,
        functionName: "app:issues",
        args: { team: "a", paginationOpts: { numItems: 0, cursor: null } },
      }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
  });

  test("a function definition the wrapper cannot register is EMBEDDED_DEFINITION", () => {
    const embedded = defineEmbedded({ component, schema });
    expect(() =>
      embedded.replicated.mutation({
        args: { [REPLAY_FIELD]: v.string() },
        handler: async () => null,
      }),
    ).toThrow(expect.objectContaining({ code: "EMBEDDED_DEFINITION" }));
  });

  test("a component answer that breaks the wrapper's assumption is EMBEDDED_INVARIANT", () => {
    expect(() =>
      projectComponentQueryResult(schema.analysis.placements, ["notes"], "embedded/rev/list", {
        page: "none",
      }),
    ).toThrow(
      expect.objectContaining({ data: expect.objectContaining({ code: "EMBEDDED_INVARIANT" }) }),
    );
  });
});
