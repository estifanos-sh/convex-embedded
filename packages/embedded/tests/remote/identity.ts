/**
 * A mid-session change of the signed-in user moves the device to that user's identity partition,
 * and the client behaves as if it had opened there: every read and watch answers from the new
 * partition's rows, replication pulls and pushes for it, and its next edit authors under its own
 * writer and lands, with no reload.
 */
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexHttpClient } from "convex/browser";
import { join } from "node:path";
import { expect, test } from "vitest";

import { api } from "../fixture/convex/_generated/api";
import * as documents from "../fixture/convex/documents";
import { SignIn } from "../fixture/signin";
import schema from "../../../../demos/app/convex/schema";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { Partition } from "../testkit/partition";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";
import { read as readTime } from "../testkit/time";

const remoteUrl = fixtureRemoteUrl();
// Each case drives a device over a hosted deployment, so the lane pass draws few of them.
const settings = {
  testCases: Number(process.env["HEGEL_CASES"] ?? 4),
  derandomize: process.env["HEGEL_SOAK"] === undefined,
  database: hegel.Database.disabled,
  suppressHealthCheck: Object.values(hegel.HealthCheck),
};
const SUBJECTS = [null, "ada", "bea"] as const;
type Subject = (typeof SUBJECTS)[number];

/** One device whose user signs in, switches and signs out while it runs. */
class Device {
  subject: Subject = null;
  private readonly settled: Array<Record<string, unknown>> = [];
  private stopTrace = (): void => undefined;

  private constructor(readonly client: ConvexEmbeddedClient) {}

  static async open(directory: string, url = remoteUrl): Promise<Device> {
    const client = new ConvexEmbeddedClient({
      modules: { documents },
      path: join(directory, "embedded.sqlite3"),
      schema,
      url,
    });
    await client.open();
    const device = new Device(client);
    device.stopTrace = client.trace.subscribe((span) => {
      for (const event of span.events) {
        if (event.name === "settled") device.settled.push({ ...event.attributes });
      }
    });
    return device;
  }

  async switch(subject: Subject): Promise<void> {
    if (subject === this.subject) return;
    this.subject = subject;
    if (subject === null) {
      this.client.auth.clear();
      return;
    }
    const accepted = new Promise<void>((resolve) => {
      this.client.auth.set(
        async () => await new SignIn(subject).token(readTime()),
        (authenticated) => {
          if (authenticated) resolve();
        },
      );
    });
    await accepted;
  }

  async title(slug: string): Promise<string | undefined> {
    const [row] = await this.client.query(api.documents.read, { slug });
    return row?.title;
  }

  /** Every settlement that did not apply. */
  get refused(): Array<Record<string, unknown>> {
    return this.settled.filter((settlement) => settlement["outcome"] !== "applied");
  }

  async close(): Promise<void> {
    this.stopTrace();
    await this.client.close();
  }
}

test("a mid-session sign-in, switch or sign-out keeps every partition reading and writing", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  await hegel.testAsync(async (tc) => {
    const steps = tc.draw(
      gs.arrays(gs.tuples(gs.booleans(), gs.sampledFrom([...SUBJECTS])), {
        minSize: 1,
        maxSize: 6,
      }),
    );
    const slug = `identity-${crypto.randomUUID()}`;
    let expected = "t";
    const directory = await Promise.resolve(Scratch.directory("embedded-identity-"));
    const device = await Device.open(directory);
    const watch = device.client.watch(api.documents.read, { slug });
    const stopWatch = watch.onUpdate(() => undefined);
    const watched = (): string | undefined => watch.localQueryResult()?.[0]?.title;
    const paged = device.client.watch(api.documents.page, {
      prefix: slug,
      paginationOpts: { numItems: 4, cursor: null },
    });
    const stopPaged = paged.onUpdate(() => undefined);
    const stops: Array<() => void> = [];
    const pagedTitle = (): unknown => {
      const result: unknown = paged.localQueryResult();
      return (result as { page?: Array<{ title?: unknown }> } | undefined)?.page?.[0]?.title;
    };
    try {
      const created = await device.client.mutation(api.documents.write, { slug, title: expected });
      // A query that throws while its row is missing: a partition that has not pulled the row
      // yet answers an error, and the watch answers the row once it lands.
      const outline = device.client.watch(api.documents.outline, { id: created._id });
      stops.push(outline.onUpdate(() => undefined));
      const outlined = (): unknown => {
        try {
          return outline.localQueryResult();
        } catch (error) {
          return `error: ${String(error)}`;
        }
      };
      const agree = async (what: string): Promise<void> => {
        await waitUntil(
          async () => (await hosted.query(api.documents.read, { slug }))[0]?.title,
          (title) => title === expected,
          `${what}: the deployment holds ${JSON.stringify(expected)}`,
        );
        await waitUntil(
          () => device.title(slug),
          (title) => title === expected,
          `${what}: ${device.subject ?? "signed out"} reads ${JSON.stringify(expected)}`,
        );
        await waitUntil(
          async () => watched(),
          (title) => title === expected,
          `${what}: ${device.subject ?? "signed out"} watches ${JSON.stringify(expected)}`,
        );
        await waitUntil(
          async () => JSON.stringify(outlined()),
          (body) => body === "[]",
          `${what}: ${device.subject ?? "signed out"} outlines the body`,
        );
        await waitUntil(
          async () => pagedTitle(),
          (title) => title === expected,
          `${what}: ${device.subject ?? "signed out"} pages ${JSON.stringify(expected)}`,
        );
      };
      await agree("created");
      for (const [index, [edit, subject]] of steps.entries()) {
        if (!edit) {
          await device.switch(subject);
          await agree(`switched to ${subject ?? "signed out"}`);
          continue;
        }
        const [row] = await device.client.query(api.documents.read, { slug });
        if (row === undefined) throw new Error(`${slug} is not held before edit ${index}`);
        const insert = String.fromCharCode(97 + (index % 26));
        await device.client.mutation(api.documents.retitle, {
          id: row._id,
          index: Array.from(expected).length,
          delete: 0,
          insert,
        });
        expected += insert;
        await agree(`edit ${index} as ${device.subject ?? "signed out"}`);
      }
      expect(device.refused).toEqual([]);
    } finally {
      stopWatch();
      stopPaged();
      for (const stop of stops) stop();
      await device.close();
    }
  }, settings);
}, 600_000);

/**
 * An edit a partition holds unpushed while its user signs in elsewhere is never lost or doubled:
 * it lands once, from the session of the identity it was made under, and every partition reads
 * it once it has.
 */
test("an edit held across a sign-in lands once and every partition reads it", async () => {
  const hosted = new ConvexHttpClient(remoteUrl);
  await hegel.testAsync(
    async (tc) => {
      const subject = tc.draw(gs.sampledFrom(["ada", "bea"] as const));
      const insert = tc.draw(gs.sampledFrom(["x", "yz", "\u00e9"]));
      const slug = `identity-held-${crypto.randomUUID()}`;
      const proxy = await Partition.open(remoteUrl);
      const directory = await Promise.resolve(Scratch.directory("embedded-identity-held-"));
      const device = await Device.open(directory, proxy.url);
      const hostedTitle = async (): Promise<string | undefined> =>
        (await hosted.query(api.documents.read, { slug }))[0]?.title;
      const stopWatch = device.client.watch(api.documents.read, { slug }).onUpdate(() => undefined);
      const expected = `t${insert}`;
      const reads = async (what: string): Promise<void> => {
        await waitUntil(hostedTitle, (title) => title === expected, `${what}: the deployment`);
        await waitUntil(
          () => device.title(slug),
          (title) => title === expected,
          `${what}: ${device.subject ?? "signed out"} reads ${JSON.stringify(expected)}`,
        );
      };
      try {
        const created = await device.client.mutation(api.documents.write, { slug, title: "t" });
        await waitUntil(hostedTitle, (title) => title === "t", "the deployment holds the document");
        proxy.down();
        await device.client.mutation(api.documents.retitle, {
          id: created._id,
          index: 1,
          delete: 0,
          insert,
        });
        expect(await device.title(slug)).toBe(expected);
        const signedIn = device.switch(subject);
        proxy.up();
        await signedIn;
        await device.switch(null);
        await reads("back signed out");
        await device.switch(subject);
        await reads(`signed in as ${subject}`);
        expect(device.refused).toEqual([]);
      } finally {
        stopWatch();
        await device.close();
        await proxy.close();
      }
    },
    { ...settings, testCases: Math.min(settings.testCases, 3) },
  );
}, 600_000);
