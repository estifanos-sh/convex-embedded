import { render } from "solid-js/web";
import { expect, test } from "vitest";

import { ReplicationTab } from "../../src/devtools/ui/tabs/replication";
import { emptySnapshot, type EmbeddedDevtoolsSource } from "../../src/devtools/core/types";

test("replication performance cards react to a new source snapshot", async () => {
  let snapshot = emptySnapshot();
  const listeners = new Set<() => void>();
  const source = {
    getSnapshot: () => snapshot,
    subscribe: (_view: "replication", listener: () => void) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  } as unknown as EmbeddedDevtoolsSource;
  const root = document.createElement("div");
  document.body.append(root);
  const dispose = render(() => <ReplicationTab source={source} />, root);
  try {
    expect(root.textContent).not.toContain("Wake requests (count / local count)");
    snapshot = {
      ...snapshot,
      performance: {
        bucketCount: 1,
        currentBucketAgeMs: 12,
        buckets: [
          {
            startedAt: 0,
            wakeRequests: 9,
            localProgressWakeRequests: 3,
            ticks: 4,
            transportOnlyTicks: 1,
            errors: 0,
            offline: 0,
            queueDepthLast: 2,
            queueDepthMax: 5,
            queueDepthSum: 7,
            mutationCount: 1,
            mutationErrors: 0,
            mutationDurationSumMs: 8,
            mutationDurationMaxMs: 8,
          },
        ],
      },
    };
    for (const listener of listeners) listener();
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(root.textContent).toContain("Wake requests (count / local count)");
    expect(root.textContent).toContain("9 / 3");
  } finally {
    dispose();
    root.remove();
  }
});
