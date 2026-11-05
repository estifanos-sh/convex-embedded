import { randomBytes } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Twice } from "../../../docs/spec/files/upload.yaml";

const store = makeFunctionReference<"mutation">("attachments:store");
const list = makeFunctionReference<"query">("attachments:list");

type Mode = "convex-400" | "convex-500" | "portal-200" | "proxy-403" | "forward";

const PAST = 4;

const REFUSED: readonly Mode[] = ["convex-400", "convex-500"];
const WAITING: readonly Mode[] = ["portal-200", "proxy-403"];

/** The `posted` product check: {@link Twice}, `bench/SPEC.md`. */
export class PostedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "posted");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the posted check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const hosted = new ConvexHttpClient(url);
    const bytes = new Uint8Array(randomBytes(4096)).slice().buffer;
    let mode: Mode = "forward";
    let posts = 0;
    let reached: { count: number; resolve: () => void } | undefined;
    const server = createServer((request, response) => {
      posts += 1;
      if (reached !== undefined && posts >= reached.count) reached.resolve();
      void PostedCheck.answer(mode, request, response);
    });
    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    const port = typeof address === "object" && address !== null ? address.port : 0;
    const reports: Record<string, unknown>[] = [];

    for (const trial of [...REFUSED, ...WAITING]) {
      stage = trial;
      mode = trial;
      posts = 0;
      const run = `${trial}-${crypto.randomUUID().slice(0, 8)}`;
      const device = new Replica(join(stores, `posted-${run}`, "store.db"), url, {
        uploads: `http://127.0.0.1:${port}/post?to=`,
      });
      await device.open(true);
      const unwatch = device.watch<unknown[]>(list, { run }, () => {});
      const bounded = async (what: string, waited: Promise<unknown>) => {
        let timer: ReturnType<typeof setTimeout> | undefined;
        const late = new Promise<false>((resolve) => {
          timer = setTimeout(() => resolve(false), settleMs);
        });
        const landed = await Promise.race([waited.then(() => true as const), late]);
        clearTimeout(timer);
        if (!landed) failures.push(`${trial}: ${what} within ${settleMs} ms`);
      };
      await bounded("the device to come online", device.idle());
      await device.mutation(store, { run, n: 0, bytes, type: "" });
      const waits = WAITING.includes(trial);
      if (waits) {
        await bounded(
          `${PAST} posts`,
          new Promise<void>((resolve) => {
            reached = { count: PAST, resolve };
            if (posts >= PAST) resolve();
          }),
        );
        if (device.settled.some(({ function: name }) => name === "attachments:store"))
          failures.push(`${trial}: the record settled while the answer was no deployment's`);
        mode = "forward";
      }
      await bounded("the record to settle", device.idle());
      const settled = device.settled.findLast(({ function: name }) => name === "attachments:store");
      const there = PostedCheck.rows(await hosted.query(list, { run }));
      const here = PostedCheck.rows(await device.query(list, { run }));
      unwatch();
      await device.destroy();
      const report = {
        trial,
        outcome: settled?.outcome ?? null,
        code: settled?.code ?? null,
        posts,
        rowsThere: there.length,
        rowsHere: here.length,
      };
      reports.push(report);
      const refused = REFUSED.includes(trial);
      if (refused) {
        if (
          report.outcome !== "rejected" ||
          report.code !== "EMBEDDED_REJECTED" ||
          posts !== 2 ||
          there.length !== 0 ||
          here.length !== 0
        )
          failures.push(`${trial}: ${JSON.stringify(report)}`);
      } else if (report.outcome === "rejected" || there.length !== 1 || here.length !== 1) {
        failures.push(`${trial}: ${JSON.stringify(report)}`);
      }
    }
    server.close();
    const report = { scale, trials: reports, check: { pass: failures.length === 0, failures } };
    console.info(`check posted: ${JSON.stringify(report)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.posted.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private static rows(answer: unknown): unknown[] {
    return Array.isArray(answer) ? answer : [];
  }

  private static async answer(
    mode: Mode,
    request: IncomingMessage,
    response: ServerResponse,
  ): Promise<void> {
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(Buffer.from(chunk));
    const body = Buffer.concat(chunks);
    const send = (status: number, type: string, text: string) => {
      response.writeHead(status, { "content-type": type });
      response.end(text);
    };
    switch (mode) {
      case "convex-400":
        return send(
          400,
          "application/json",
          JSON.stringify({ code: "InvalidStoreFileToken", message: "the token expired" }),
        );
      case "convex-500":
        return send(
          500,
          "application/json",
          JSON.stringify({
            code: "InternalServerError",
            message: "Your request couldn't be completed",
          }),
        );
      case "portal-200":
        return send(200, "text/html", "<html>sign in to the network</html>");
      case "proxy-403":
        return send(403, "text/html", "<html>blocked by the network</html>");
      case "forward": {
        const target = new URL(request.url ?? "", "http://127.0.0.1").searchParams.get("to") ?? "";
        const forwarded = await fetch(target, {
          method: "POST",
          headers: {
            "content-type": request.headers["content-type"] ?? "application/octet-stream",
          },
          body,
        });
        return send(
          forwarded.status,
          forwarded.headers.get("content-type") ?? "application/json",
          await forwarded.text(),
        );
      }
    }
  }
}
