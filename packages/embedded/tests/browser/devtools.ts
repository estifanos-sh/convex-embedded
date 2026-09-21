import { makeFunctionReference } from "convex/server";
import { expect, test, vi } from "vitest";

import { getTimerTime } from "../../src/lib/time";

const createDocument = makeFunctionReference<
  "mutation",
  { slug?: string; title?: string; updatedAt?: number },
  { _id: string; title: string }
>("documents:write");

async function mount() {
  localStorage.setItem(
    "convex-embedded.storageId",
    `devtools-${getTimerTime()}-${Math.random().toString(36).slice(2)}`,
  );
  localStorage.setItem("convex-embedded-devtools-tab", "data");
  const [{ ConvexEmbeddedClient }, { EmbeddedDevtools }] = await Promise.all([
    import("@estifanos-sh/convex-embedded/browser"),
    import("@estifanos-sh/convex-embedded/devtools"),
  ]);
  const client = new ConvexEmbeddedClient();
  const target = document.createElement("div");
  document.body.append(target);
  const panel = EmbeddedDevtools.open(client, { defaultOpen: true, target });
  const shown = () => document.querySelector(".ce-root")?.textContent ?? "";
  const eventually = (assertion: () => void) => vi.waitFor(assertion, { timeout: 10_000 });
  const close = async () => {
    panel.close();
    target.remove();
    await client.close();
  };
  return { client, close, eventually, panel, shown };
}

test("a panel mounted before client.open() waits, then lists the tables and follows commits", async () => {
  const { client, close, eventually, shown } = await mount();
  try {
    await eventually(() => expect(shown()).toContain("Waiting for the client."));
    await client.open();
    await eventually(() => expect(shown()).toContain("_scheduled_jobs"));
    expect(shown()).not.toContain("Waiting for the client.");
    const items = [...document.querySelectorAll<HTMLButtonElement>(".ce-item")];
    items.find((item) => item.textContent === "documents")?.click();
    const title = `devtools-row-${getTimerTime()}`;
    await client.mutation(createDocument, { slug: title, title, updatedAt: getTimerTime() });
    await eventually(() => expect(shown()).toContain(title));
  } finally {
    await close();
  }
});

test("closing the panel during a pending row read leaves nothing behind", async () => {
  const { client, close, eventually, panel, shown } = await mount();
  try {
    await client.open();
    await eventually(() => expect(shown()).toContain("documents"));
    const errors: unknown[] = [];
    const onError = (event: ErrorEvent | PromiseRejectionEvent) => errors.push(event);
    window.addEventListener("error", onError);
    window.addEventListener("unhandledrejection", onError);
    try {
      const title = `devtools-late-${getTimerTime()}`;
      const written = client.mutation(createDocument, { slug: title, title, updatedAt: 1 });
      panel.close();
      await written;
      await new Promise((resolve) => setTimeout(resolve, 300));
      expect(shown()).toBe("");
      expect(errors).toEqual([]);
    } finally {
      window.removeEventListener("error", onError);
      window.removeEventListener("unhandledrejection", onError);
    }
  } finally {
    await close();
  }
});
