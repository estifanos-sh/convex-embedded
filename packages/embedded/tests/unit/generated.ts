import { expect, test } from "vitest";

import {
  EMBEDDED_LOCAL_GRAPH_HASH,
  EMBEDDED_LOCAL_REFERENCE,
  Local,
  localFacade,
} from "../../src/local/internal";

test("generated local facades freeze an artifact-bound clone without changing the source export", () => {
  const source = {
    setup: {
      __embeddedPlacement: "local",
      handler: () => undefined,
      kind: "action",
      placement: "local",
      visibility: "internal",
    },
  };

  const facade = localFacade("local/setup", "artifact", source);

  expect(facade.setup).not.toBe(source.setup);
  expect(Object.isFrozen(facade)).toBe(true);
  expect(Object.isFrozen(facade.setup)).toBe(true);
  expect(Local.decode(facade.setup)?.[EMBEDDED_LOCAL_REFERENCE]).toBe("local/setup:setup");
  expect(Local.decode(facade.setup)?.[EMBEDDED_LOCAL_GRAPH_HASH]).toBe("artifact");
  expect(Local.decode(source.setup)?.[EMBEDDED_LOCAL_REFERENCE]).toBeUndefined();
  expect(Local.decode(source.setup)?.[EMBEDDED_LOCAL_GRAPH_HASH]).toBeUndefined();
});
