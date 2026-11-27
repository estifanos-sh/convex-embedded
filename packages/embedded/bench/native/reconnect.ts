import { ConvexClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId, Value } from "convex/values";

import diagnostics, { type Spec } from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import { ConvexEmbeddedClient } from "../../src/native/client";
import { handle } from "../../src/client/handle";

interface Listed {
  page: { _id: GenericId<"notes">; length: number }[];
}

const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const list = makeFunctionReference<"query">("notes:list");

/** Past the deployment's 120 s ping timeout (convex-backend `local_backend/src/subs`). */
const HELD_MS = 150_000;
const WRITES = 20;
const HOSTED_WRITES = 5;

/**
 * The reconnect check: a device replicating one note with the deployment at `url` writes to it,
 * then its sockets stop handing frames on (`hold`) while the device sends nothing and a second
 * client writes the note over HTTP, so the reader stops behind the first frame and the deployment
 * times the connection out. Once released, the device writes again, and the check waits until the
 * device and the deployment both hold every write exactly once. Each step is logged under `mark`.
 */
export class Reconnect {
  private readonly native: Spec;
  private readonly hosted: ConvexClient;
  private readonly run = Math.random().toString(36).slice(2, 10);
  private readonly started = Date.now();

  constructor(
    private readonly url: string,
    private readonly mark: string,
  ) {
    if (diagnostics == null) throw new Error("the native module is not linked");
    this.native = diagnostics;
    this.hosted = new ConvexClient(url);
  }

  async check(path: string): Promise<void> {
    const client = new ConvexEmbeddedClient(this.url, { path });
    const stops = [
      client[handle].connection.subscribe(({ replication }) =>
        this.log("connection", { ...replication }),
      ),
    ];
    try {
      await client.open();
      const listArgs = { run: this.run, paginationOpts: { numItems: 1, cursor: null } };
      // Held for the whole check: a row leaves the device once no query it holds lists it.
      const keep = client.watchQuery(list, listArgs).onUpdate(() => undefined);
      stops.push(keep);
      const [hostedId] = (await this.hosted.mutation(seed, {
        run: this.run,
        count: 1,
      })) as GenericId<"notes">[];
      const held = await this.until(client, listArgs, (page) => page.length === 1);
      const id = held.page[0]!._id;
      await this.type(client, id, "a");
      await this.converge(client, listArgs, WRITES);

      // The hold sits before the client's ingress, which then knows of no frame waiting, so it
      // starts only once the client has nothing in flight and so no deadline to pass.
      await this.idle(client);
      this.native.hold();
      this.log("held", {});
      try {
        for (let at = 0; at < HOSTED_WRITES; at += 1) {
          await this.hosted.mutation(type, { id: hostedId!, text: "b" });
        }
        this.log("hosted", { writes: HOSTED_WRITES });
        await new Promise((resolve) => setTimeout(resolve, HELD_MS));
      } finally {
        this.native.resume();
        this.log("released", {});
      }

      await this.type(client, id, "c");
      await this.converge(client, listArgs, 2 * WRITES + HOSTED_WRITES);
    } finally {
      for (const stop of stops) stop();
      await client.close();
      await this.hosted.close();
    }
  }

  private async type(client: ConvexEmbeddedClient, id: GenericId<"notes">, text: string) {
    for (let at = 0; at < WRITES; at += 1) await client.mutation(type, { id, text });
    this.log("typed", { text, writes: WRITES });
  }

  /**
   * Waits until the device and the deployment both read the note at `length` or past it, and
   * refuses either reading anything but `length`: past it is a duplicated write.
   */
  private async converge(
    client: ConvexEmbeddedClient,
    args: Record<string, Value>,
    length: number,
  ): Promise<void> {
    const reached = (page: Listed["page"]) => (page[0]?.length ?? 0) >= length;
    const [device, deployment] = await Promise.all([
      this.until(client, args, reached),
      new Promise<Listed>((resolve) => {
        const stop = this.hosted.onUpdate(list, args, (answer: Listed) => {
          if (!reached(answer.page)) return;
          stop();
          resolve(answer);
        });
      }),
    ]);
    const lengths = { device: device.page[0]?.length, deployment: deployment.page[0]?.length };
    this.log("converged", { expected: length, ...lengths });
    if (lengths.device !== length || lengths.deployment !== length) {
      throw new Error(`expected ${length} writes, read ${JSON.stringify(lengths)}`);
    }
  }

  private idle(client: ConvexEmbeddedClient): Promise<void> {
    return new Promise<void>((resolve) => {
      const check = ({ replication }: { replication: { status: string; sync?: string } }) => {
        if (replication.status !== "online" || replication.sync !== "idle") return false;
        resolve();
        return true;
      };
      if (check(client[handle].connection.get())) return;
      const stop = client[handle].connection.subscribe((state) => {
        if (check(state)) stop();
      });
    });
  }

  private until(
    client: ConvexEmbeddedClient,
    args: Record<string, Value>,
    settled: (page: Listed["page"]) => boolean,
  ): Promise<Listed> {
    const watch = client.watchQuery(list, args);
    return new Promise<Listed>((resolve) => {
      const check = () => {
        let answer: Listed | undefined;
        try {
          answer = watch.localQueryResult() as Listed | undefined;
        } catch {
          return;
        }
        if (answer === undefined || !settled(answer.page)) return;
        stop();
        resolve(answer);
      };
      const stop = watch.onUpdate(check);
      check();
    });
  }

  private log(step: string, detail: Record<string, unknown>): void {
    const at = Date.now() - this.started;
    console.log(`${this.mark} ${step} ${JSON.stringify({ at, ...detail })}`);
  }
}
