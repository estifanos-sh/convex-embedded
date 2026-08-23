import { expect, test } from "vite-plus/test";

import { pageOptions } from "../../src/component/pagination";

test("forwards supported component pagination bounds", () => {
  expect(
    pageOptions(
      {
        cursor: "start",
        endCursor: "end",
        id: 7,
        maximumBytesRead: 4_096,
        maximumRowsRead: 32,
        numItems: 1,
      },
      8,
    ),
  ).toEqual({
    cursor: "start",
    endCursor: "end",
    id: 7,
    maximumBytesRead: 4_096,
    maximumRowsRead: 32,
    numItems: 8,
  });
});

test("defaults only the component read cap", () => {
  expect(pageOptions({ cursor: null, numItems: 2 }, 2)).toEqual({
    cursor: null,
    maximumRowsRead: 3,
    numItems: 2,
  });
});
