// node --import ./packages/embedded/bench/p2p/hook.ts packages/embedded/bench/p2p/device.ts \
//   <application> <store> <url> <name> <steps>
//
// The notes demo on Node, driven as `demos/notes/swift/Notes/Drill.swift` drives the iOS app: each
// step of `<steps>` (joined by `,`) runs in order and prints `<ms> drill <step> done`, with the
// same lines the app logs between (`drill request`, `drill unlock`, `drill wrote`, `drill saw`,
// `dump`), so `bench/p2p.ts` reads every host alike. The process stays open after the last step,
// its session linked, until the harness ends it.
import { createInterface } from "node:readline";

import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import { Session } from "@estifanos-sh/convex-embedded/peer";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { SignIn } from "../../../../demos/notes/lib/signin.ts";
import { record, text } from "../../src/lib/record.ts";

const LETTERS = "abcdefghijklmnopqrstuvwxyz";
const ALL = { numItems: 200, cursor: null };
const FIRST = { numItems: 1, cursor: null };

type Args = Record<string, Value>;

class Device {
  private readonly client: ConvexEmbeddedClient;
  private readonly session: Session;

  constructor(client: ConvexEmbeddedClient, session: Session) {
    this.client = client;
    this.session = session;
  }

  static async open(application: string, path: string, url: string, name: string): Promise<Device> {
    const client = new ConvexEmbeddedClient(url, { application, path });
    const signIn = new SignIn(name);
    client.setAuth(() => signIn.token(Date.now()));
    await client.open();
    return new Device(client, await Session.open(client));
  }

  print(line: string): void {
    process.stdout.write(`${Date.now()} drill ${line}\n`);
  }

  mutation(name: string, args: Args): Promise<unknown> {
    return this.client.mutation(makeFunctionReference<"mutation">(name), args);
  }

  /** The query's first answer `found` reads a value from, each later answer read until one does. */
  until<T>(name: string, args: Args, found: (answer: unknown) => T | undefined): Promise<T> {
    return new Promise((resolve, reject) => {
      const stop = this.client.onUpdate(
        makeFunctionReference<"query">(name),
        args,
        (answer: unknown) => {
          const value = found(answer);
          if (value === undefined) return;
          queueMicrotask(() => stop());
          resolve(value);
        },
        reject,
      );
    });
  }

  answer(name: string, args: Args): Promise<unknown> {
    return this.until(name, args, (answer) => ({ answer })).then(({ answer }) => answer);
  }

  async spaces(): Promise<Array<{ id: string; name: string; kind: string }>> {
    const listed = record(await this.answer("spaces:list", { paginationOpts: ALL }));
    const page = Array.isArray(listed?.page) ? listed.page : [];
    return page.flatMap((row: unknown) => {
      const space = record(record(row)?.space);
      const id = text(space?._id);
      const kind = text(space?.kind);
      const name = text(record(record(row)?.home)?.title) ?? "";
      return id === undefined || kind === undefined ? [] : [{ id, name, kind }];
    });
  }

  async pages(space: string): Promise<Array<{ id: string; title: string }>> {
    const listed = record(await this.answer("pages:list", { space, paginationOpts: ALL }));
    const page = Array.isArray(listed?.page) ? listed.page : [];
    return page.flatMap((row: unknown) => {
      const id = text(record(row)?._id);
      const title = text(record(row)?.title);
      return id === undefined || title === undefined ? [] : [{ id, title }];
    });
  }

  /** The page titled `title` in a shared space, or the space of that name's home. */
  async find(title: string): Promise<{ space: string; page: string } | undefined> {
    for (const space of await this.spaces()) {
      if (space.kind !== "shared") continue;
      const found = (await this.pages(space.id)).find((page) => page.title === title);
      if (found !== undefined) return { space: space.id, page: found.id };
    }
    return undefined;
  }

  /** The first block of `page`: its id and text, as the iOS app's `exchange` reads it. */
  static first(answer: unknown): { id: string; text: string } | undefined {
    const rows = record(answer)?.page;
    const row = record(Array.isArray(rows) ? rows[0] : undefined);
    const id = text(row?._id);
    const content = text(record(row?.content)?.text);
    return id === undefined || content === undefined ? undefined : { id, text: content };
  }

  async step(step: string): Promise<void> {
    const [verb = "", rest = ""] = step.split(/:(.*)/s);
    const parts = rest.split("|");
    switch (verb) {
      case "made": {
        const [kind = "shared", name = ""] = parts;
        if (!(await this.spaces()).some((space) => space.name === name))
          await this.mutation("spaces:create", { kind, title: name });
        break;
      }
      case "page": {
        const [spaceName, title = "", body = ""] = parts;
        const space = (await this.spaces()).find((one) => one.name === spaceName);
        if (space === undefined) break;
        const page = await this.mutation("pages:create", {
          space: space.id,
          parent: null,
          after: null,
          title,
        });
        await this.mutation("blocks:insert", {
          space: space.id,
          page: text(page) ?? "",
          parent: null,
          after: null,
          type: "paragraph",
          props: {},
          text: body,
        });
        break;
      }
      case "request": {
        const request = await this.until("_embedded/keys:state", {}, (answer) => {
          const keys = record(answer);
          if (keys?.kind === "unlocked") return "none";
          return text(keys?.request);
        });
        this.print(`request ${request}`);
        break;
      }
      case "unlocked":
        await this.until("_embedded/keys:state", {}, (answer) =>
          record(answer)?.kind === "unlocked" ? true : undefined,
        );
        break;
      case "unlock": {
        try {
          await this.mutation("_embedded/keys:unlock", { value: rest });
          this.print("unlock ok");
        } catch (error) {
          this.print(`unlock ${error instanceof Error ? error.message : String(error)}`);
        }
        break;
      }
      case "linked":
        await new Promise<void>((resolve) => {
          const linked = () => {
            const state = this.session.state();
            return state.kind === "open" && state.links > 0;
          };
          if (linked()) return resolve();
          const stop = this.session.subscribeToState(() => {
            if (!linked()) return;
            stop();
            resolve();
          });
        });
        break;
      case "offline":
      case "idle":
        await new Promise<void>((resolve) => {
          const reached = () => {
            const state = this.client.connectionState();
            return verb === "offline"
              ? !state.isWebSocketConnected
              : state.isWebSocketConnected && state.inflightMutations === 0;
          };
          if (reached()) return resolve();
          const stop = this.client.subscribeToConnectionState(() => {
            if (!reached()) return;
            stop();
            resolve();
          });
        });
        break;
      case "open": {
        const found = await this.find(rest);
        if (found === undefined) break;
        const query = makeFunctionReference<"query">("pages:blocks");
        this.client.onUpdate(query, { id: found.page, paginationOpts: ALL }, () => undefined);
        await this.answer("pages:outline", { id: found.page });
        await this.answer("pages:blocks", { id: found.page, paginationOpts: ALL });
        break;
      }
      case "exchange":
        await this.exchange(parts);
        break;
      case "dump":
        await this.dump();
        break;
      default:
        this.print(`unknown ${step}`);
    }
    this.print(`${step} done`);
  }

  async exchange([mine = "", theirs = "", count = "0", gap = "0"]: string[]): Promise<void> {
    const n = Number(count);
    const [own, other] = [await this.find(mine), await this.find(theirs)];
    if (own === undefined || other === undefined) return;
    let block = Device.first(
      await this.answer("pages:blocks", { id: own.page, paginationOpts: FIRST }),
    );
    if (block === undefined) return;
    let seen = 0;
    const watched = this.until(
      "pages:blocks",
      { id: other.page, paginationOpts: FIRST },
      (answer) => {
        const letters = (Device.first(answer)?.text ?? "").replace(/[^a-z]/g, "").length;
        if (letters > seen) {
          seen = letters;
          this.print(`saw ${seen}`);
        }
        return seen >= n ? true : undefined;
      },
    );
    for (let at = 0; at < n; at++) {
      const next = block.text + LETTERS[at % LETTERS.length];
      try {
        await this.mutation("blocks:type", { id: block.id, text: next, base: block.text });
        block = { id: block.id, text: next };
        this.print(`wrote ${at + 1}`);
      } catch (error) {
        this.print(`write failed ${error instanceof Error ? error.message : String(error)}`);
      }
      await new Promise((resolve) => setTimeout(resolve, Number(gap)));
    }
    await watched;
  }

  async dump(): Promise<void> {
    for (const space of await this.spaces()) {
      if (space.kind !== "shared") continue;
      const shown: string[] = [];
      for (const page of await this.pages(space.id)) {
        const rows = record(
          await this.answer("pages:blocks", { id: page.id, paginationOpts: ALL }),
        )?.page;
        const texts = Array.isArray(rows)
          ? rows.map((row: unknown) => text(record(record(row)?.content)?.text))
          : [];
        shown.push(`${page.title} => ${texts.join(" / ")}`);
      }
      process.stdout.write(`${Date.now()} dump ${space.name}: ${shown.sort().join(" || ")}\n`);
    }
  }
}

const [application, store, url, name, steps] = process.argv.slice(2);
if (application === undefined || store === undefined || url === undefined || name === undefined)
  throw new Error("usage: device.ts <application> <store> <url> <name> <steps>");
const device = await Device.open(application, store, url, name);
const run = async (line: string): Promise<void> => {
  for (const step of line.split(",").filter((one) => one !== "")) await device.step(step);
};
// Later steps arrive a line each on stdin, run in order, as a relaunch hands the iOS app its next.
let queue = run(steps ?? "");
createInterface({ input: process.stdin }).on("line", (line) => {
  queue = queue.then(() => run(line));
});
