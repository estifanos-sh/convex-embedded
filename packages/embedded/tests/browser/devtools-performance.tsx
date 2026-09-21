import { expect, test } from "vitest";

import { DevtoolsSource } from "../../src/devtools/core/source";
import { ReplicationTab } from "../../src/devtools/ui/tabs/replication";
import { getWallTime } from "../../src/lib/time";
import { devtoolsClient, devtoolsRuntime } from "../testkit/devtools";

test("replication performance cards react to a new source snapshot", async () => {
  const client = devtoolsClient(devtoolsRuntime());
  const source = new DevtoolsSource(client);
  const tab = new ReplicationTab(source);
  const root = document.createElement("div");
  document.body.append(root);
  tab.open(root);
  try {
    expect(root.textContent).not.toContain("Wake requests");
    const at = getWallTime();
    client.trace.publish({
      id: "remote:1",
      name: "remote.tick",
      start: at,
      end: at,
      attributes: { attempt: 1, wake_count: 9, "push.accepted": 1 },
      events: [],
    });
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(root.textContent).toContain("Wake requests");
    expect(root.textContent).toContain("Remote ticks (count / transport-only count)");
    expect(root.textContent).toContain("1 / 0");
  } finally {
    tab.close();
    source.close();
    root.remove();
  }
});
