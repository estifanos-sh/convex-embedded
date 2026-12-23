import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { Backend } from "../../../../tools/backend.ts";
import { Application } from "./application.ts";
import { Device, pause, Session } from "./device.ts";
import { Origin } from "./origin.ts";
import type { Ran } from "./scale.ts";

/** How long the row leaves an opened device before it reads what its calls came to. */
const SETTLE = 10_000;

/**
 * The `carried` row: a signed-in Chromium page calls a plain mutation its worker dies before
 * reading, so only the page's stage holds it, and the browser is closed. The profile opened again
 * runs the call once as the account that made it, by one page or by two at once, and never as
 * another account, whose page leaves it staged for its own (docs/spec/runtime/tabs.yaml, Carried;
 * docs/spec/storage/stage.yaml, Stamped).
 */
export class CarriedCheck {
  private readonly page: string;
  private readonly convex: string;
  private readonly cache: string;
  private readonly application: Application;

  constructor(page: string, convex: string, functions: string, cache: string) {
    this.page = page;
    this.convex = convex;
    this.cache = cache;
    this.application = new Application(convex, functions, cache);
  }

  /** The row's gates, read as a harness's so `bench/oracle/reds.json` can list one red alone. */
  async run(): Promise<Ran> {
    const backend = await Backend.open(`carried-${process.pid}`, this.convex, this.cache);
    const scratch: string[] = [];
    const origin = await Origin.open(this.page, this.page);
    try {
      scratch.push(await this.application.deploy(backend));
      const ada = await Session.open(this.application, backend, "ada");
      const bob = await Session.open(this.application, backend, "bob");
      const landed = async (session: Session, run: string): Promise<number> => {
        const rows = await this.application.called(
          backend,
          "query",
          "owned:mine",
          { run },
          await session.token(),
        );
        return Array.isArray(rows) ? rows.length : -1;
      };
      const gates: string[] = [];
      let passing = true;
      const gate = (name: string, passed: boolean, saw: string): void => {
        passing &&= passed;
        gates.push(`gate ${JSON.stringify({ gate: name, pass: passed, saw })}`);
        console.log(`gate carried ${name}: ${passed ? "pass" : "FAIL"} (${saw})`);
      };
      /** A profile whose stage alone holds Ada's call of `run`. */
      const stranded = async (run: string): Promise<string> => {
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        const device = await Device.open(profile, origin.url, backend.url, () => ada.token());
        await device.sign();
        device.kill(2_000);
        // The worker is inside its busy wait before the page makes the call.
        await pause(500);
        device.page.evaluate((to) => globalThis.typist.add(to), run).catch(() => undefined);
        await pause(3_000);
        const staged = await device.stages(run);
        await device.close();
        if (staged !== 1 || (await landed(ada, run)) !== 0)
          throw new Error(`carried: ${run} was not left to the stage alone`);
        return profile;
      };

      for (const tabs of [1, 2]) {
        const run = `tabs-${tabs}`;
        const profile = await stranded(run);
        const device = await Device.open(profile, origin.url, backend.url, () => ada.token());
        const pages = [device];
        while (pages.length < tabs) pages.push(await device.another(() => ada.token()));
        await Promise.all(pages.map((page) => page.sign()));
        await pause(SETTLE);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          `call lands once from ${tabs === 1 ? "one signed-in tab" : "two tabs signing in at once"}`,
          rows === 1 && staged === 0,
          `landed ${rows}, staged ${staged}`,
        );
      }

      // Bob's page, then Ada's own sign-in in the same page.
      {
        const run = "switched";
        const profile = await stranded(run);
        let session = bob;
        const device = await Device.open(profile, origin.url, backend.url, () => session.token());
        await device.sign();
        await pause(SETTLE);
        const others = await landed(bob, run);
        const early = await landed(ada, run);
        const kept = await device.stages(run);
        gate(
          "call stays staged under another account",
          others === 0 && early === 0 && kept === 1,
          `landed as the other ${others}, as its own ${early}, staged ${kept}`,
        );
        session = ada;
        await device.sign();
        await pause(SETTLE);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "call lands once when its account signs in after another",
          rows === 1 && staged === 0 && (await landed(bob, run)) === 0,
          `landed ${rows}, staged ${staged}`,
        );
      }

      // Ada's page, whose source names Bob to the read made for the ended page's call alone.
      {
        const run = "renamed";
        const profile = await stranded(run);
        let answered = false;
        let released = false;
        let misnamed = 0;
        const device = await Device.open(profile, origin.url, backend.url, async (forced) => {
          // The page's own unforced reads are all asked before the first of them is answered.
          if (!forced && answered && !released) {
            misnamed += 1;
            return await bob.token();
          }
          const token = await ada.token();
          answered = true;
          return token;
        });
        await device.sign();
        await pause(SETTLE);
        const others = await landed(bob, run);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        const stamped = (await device.held()).some((line) => line.includes(bob.subject));
        gate(
          "call never runs as another account its token source names",
          others === 0 && rows === 0 && staged === 1 && misnamed > 0,
          `landed as the other ${others}, as its own ${rows}, staged ${staged}, reads that named the other ${misnamed}`,
        );
        gate(
          "page keeps its own stamp when that read names another account",
          !stamped,
          stamped ? "a stamp names the other account" : "no stamp names the other account",
        );
        const named = await device.page.evaluate(() => globalThis.typist.named());
        gate(
          "page's getAuth keeps its own account when that read names another",
          named === ada.subject,
          named === bob.subject ? "names the other account" : `names ${String(named)}`,
        );
        released = true;
        await device.sign();
        await pause(SETTLE);
        const late = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "call lands once when its source names its account again",
          late[0] === 1 && late[1] === 0 && (await landed(bob, run)) === 0,
          `landed ${late[0]}, staged ${late[1]}`,
        );
      }
      // Ada's page, suspended, makes a call; Bob's source is set before it resumes
      // (docs/spec/runtime/tabs.yaml, Suspended; docs/spec/storage/stage.yaml, Stamped).
      {
        const run = "suspended";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let session = ada;
        const device = await Device.open(profile, origin.url, backend.url, () => session.token());
        await device.sign();
        await device.page.evaluate(() => {
          document.dispatchEvent(new Event("freeze"));
        });
        device.page.evaluate((to) => globalThis.typist.add(to), run).catch(() => undefined);
        await pause(500);
        session = bob;
        await device.page.evaluate(() => globalThis.typist.sign(true));
        await device.page.evaluate(() => {
          document.dispatchEvent(new Event("resume"));
        });
        await pause(SETTLE);
        const others = await landed(bob, run);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "suspended page's call never runs as the account set before it resumes",
          others === 0 && rows + staged === 1,
          `landed as the other ${others}, as its own ${rows}, staged ${staged}`,
        );
      }
      // Ada signed out and in again: her new session is the same account under another subject
      // (docs/spec/sync/auth/partitions.yaml, Principal).
      {
        const run = "resigned";
        const profile = await stranded(run);
        const again = await Session.open(this.application, backend, "ada", true);
        const device = await Device.open(profile, origin.url, backend.url, () => again.token());
        await device.sign();
        await pause(SETTLE);
        const [rows, staged] = [await landed(again, run), await device.stages(run)];
        await device.close();
        gate(
          "call lands once when its account signs in again",
          again.subject !== ada.subject && rows === 1 && staged === 0,
          `landed ${rows}, staged ${staged}, ${again.subject === ada.subject ? "the same" : "a new"} subject`,
        );
      }
      // Ada's page signs in again while the origin's localStorage is full, and calls before the
      // new install's token is read (docs/spec/storage/stage.yaml, Quota).
      {
        const run = "full";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let release = (): void => undefined;
        let held: Promise<void> = Promise.resolve();
        const device = await Device.open(profile, origin.url, backend.url, async () => {
          await held;
          return await ada.token();
        });
        await device.sign();
        held = new Promise((done) => {
          release = done;
        });
        await device.page.evaluate(() => {
          for (let size = 1 << 20, n = 0; size > 0;) {
            try {
              localStorage.setItem(`fill-${n++}`, "x".repeat(size));
            } catch {
              size >>= 1;
            }
          }
        });
        await device.page.evaluate(() => globalThis.typist.sign(true));
        const answer = device.page.evaluate((to) => globalThis.typist.add(to), run);
        await pause(500);
        release();
        const answered = await answer;
        await pause(SETTLE);
        const rows = await landed(ada, run);
        await device.close();
        gate(
          "call refused for a full stage never lands",
          answered.includes("EMBEDDED_INADMISSIBLE") &&
            answered.includes("stageBytes") &&
            rows === 0,
          `${answered}, landed ${rows}`,
        );
      }
      // Ada's page calls while its token is held, its worker stops reading, and the token lands:
      // the call is staged and handed to a worker that never takes it before the tab dies
      // (docs/spec/storage/stage.yaml, Stamped; docs/spec/runtime/tabs.yaml, Stranded).
      {
        const run = "died";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let release = (): void => undefined;
        let held: Promise<void> = Promise.resolve();
        const device = await Device.open(profile, origin.url, backend.url, async () => {
          await held;
          return await ada.token();
        });
        await device.sign();
        held = new Promise((done) => {
          release = done;
        });
        await device.page.evaluate(() => globalThis.typist.sign(true));
        device.page.evaluate((to) => globalThis.typist.add(to), run).catch(() => undefined);
        await pause(500);
        device.kill(2_000);
        await pause(500);
        release();
        await pause(500);
        const staged = await device.stages(run);
        await device.close();
        const early = await landed(ada, run);
        const again = await Device.open(profile, origin.url, backend.url, () => ada.token());
        await again.sign();
        await pause(SETTLE);
        const [rows, kept] = [await landed(ada, run), await again.stages(run)];
        await again.close();
        gate(
          "call staged before its tab dies lands once",
          staged === 1 && early === 0 && rows === 1 && kept === 0,
          `staged ${staged} at the death, landed ${early} then ${rows}, staged ${kept}`,
        );
      }
      // A source whose every read fails, a call made before and after the first failure
      // (docs/spec/storage/stage.yaml, Stamped; docs/spec/sync/auth/switch.yaml, Paused).
      {
        const run = "unfetched";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let release = (): void => undefined;
        const held = new Promise<void>((done) => {
          release = done;
        });
        const device = await Device.open(profile, origin.url, backend.url, async () => {
          await held;
          throw new Error("the source cannot read a token");
        });
        const unanswered = pause(SETTLE).then(() => "unanswered");
        await device.page.evaluate(() => globalThis.typist.sign(true));
        const before = device.page.evaluate((to) => globalThis.typist.add(to), run);
        await pause(500);
        release();
        await pause(500);
        const after = device.page.evaluate((to) => globalThis.typist.add(to), run);
        const answered = [
          await Promise.race([before, unanswered]),
          await Promise.race([after, unanswered]),
        ];
        const staged = await device.stages(run);
        await device.close();
        gate(
          "calls of an epoch whose source fails are refused with its error",
          answered.every((one) => one.includes("the source cannot read a token")) && staged === 0,
          `${answered.join("; ")}, staged ${staged}`,
        );
      }
      // Ada signed in on this profile, which opens again offline: its source fails to read a token
      // until the network comes back, and the page writes meanwhile
      // (docs/spec/storage/stage.yaml, Stamped; docs/spec/sync/auth/switch.yaml, Paused).
      {
        const run = "offline";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let online = true;
        const token = async (): Promise<string> => {
          if (!online) throw new Error("the source cannot reach its issuer");
          return await ada.token();
        };
        const first = await Device.open(profile, origin.url, backend.url, token);
        await first.sign();
        await first.close();
        online = false;
        const device = await Device.open(profile, origin.url, backend.url, token);
        await device.offline(true);
        await device.page.evaluate(() => globalThis.typist.sign(true));
        await pause(500);
        const answer = device.page.evaluate((to) => globalThis.typist.add(to), run);
        await pause(500);
        online = true;
        await device.offline(false);
        const answered = await Promise.race([answer, pause(SETTLE).then(() => "unanswered")]);
        await pause(SETTLE);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "call made offline while its source fails lands once as the store's account",
          rows === 1 && staged === 0,
          `${answered}, landed ${rows}, staged ${staged}`,
        );
      }
      // A store that never stood for an account, opened offline: its source fails to read a token
      // until the network comes back, and the page writes meanwhile
      // (docs/spec/storage/stage.yaml, Stamped).
      {
        const run = "fresh";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let online = false;
        const device = await Device.open(profile, origin.url, backend.url, async () => {
          if (!online) throw new Error("the source cannot reach its issuer");
          return await ada.token();
        });
        await device.offline(true);
        await device.page.evaluate(() => globalThis.typist.sign(true));
        await pause(500);
        const answer = device.page.evaluate((to) => globalThis.typist.add(to), run);
        await pause(500);
        online = true;
        await device.offline(false);
        const answered = await Promise.race([answer, pause(SETTLE).then(() => "unanswered")]);
        await pause(SETTLE);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "call of a store that knows no account is refused with its failing source's error",
          answered.includes("the source cannot reach its issuer") && rows === 0 && staged === 0,
          `${answered}, landed ${rows}, staged ${staged}`,
        );
      }
      // A source that answers no token, offline: the page keeps the call signed out, and it runs
      // once the network comes back (docs/spec/storage/stage.yaml, Stamped).
      {
        const run = "empty";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        const device = await Device.open(profile, origin.url, backend.url, async () => "");
        await device.offline(true);
        await device.page.evaluate(() => globalThis.typist.sign(true));
        await pause(500);
        const answer = device.page.evaluate((to) => globalThis.typist.add(to), run);
        await pause(1_000);
        const staged = await device.stages(run);
        await device.offline(false);
        const answered = await Promise.race([answer, pause(SETTLE).then(() => "unanswered")]);
        await device.close();
        gate(
          "call of a source that answers no token is kept offline and runs signed out",
          staged === 1 && answered.includes("NOT_SIGNED_IN"),
          `staged ${staged} offline, then ${answered}`,
        );
      }
      // Ada signed in on this profile, which opens again offline and writes while its source fails;
      // Bob's token comes when the network does, then Ada signs in again
      // (docs/spec/storage/stage.yaml, Stamped; docs/spec/sync/auth/partitions.yaml, Unpushed).
      {
        const run = "rebound";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let online = true;
        let session = ada;
        const token = async (): Promise<string> => {
          if (!online) throw new Error("the source cannot reach its issuer");
          return await session.token();
        };
        const first = await Device.open(profile, origin.url, backend.url, token);
        await first.sign();
        await first.close();
        online = false;
        const device = await Device.open(profile, origin.url, backend.url, token);
        await device.offline(true);
        await device.page.evaluate(() => globalThis.typist.sign(true));
        await pause(500);
        device.page.evaluate((to) => globalThis.typist.add(to), run).catch(() => undefined);
        await pause(500);
        session = bob;
        online = true;
        await device.offline(false);
        await pause(SETTLE);
        const others = await landed(bob, run);
        const early = await landed(ada, run);
        const kept = await device.stages(run);
        gate(
          "call kept for the store's account stays while another account signs in",
          others === 0 && early === 0 && kept === 1,
          `landed as the other ${others}, as its own ${early}, staged ${kept}`,
        );
        session = ada;
        await device.sign();
        await pause(SETTLE);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "that call lands once when its account signs in again",
          rows === 1 && staged === 0 && (await landed(bob, run)) === 0,
          `landed ${rows}, staged ${staged}`,
        );
      }
      // Ada's store opens again offline under Bob's failing source, whose page calls once its
      // worker stops reading and dies; Ada then signs in again (docs/spec/storage/stage.yaml,
      // Stamped: the store's stamp carries no guess before the stage's next format).
      {
        const run = "outlived";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let online = true;
        let session = ada;
        const token = async (): Promise<string> => {
          if (!online) throw new Error("the source cannot reach its issuer");
          return await session.token();
        };
        const first = await Device.open(profile, origin.url, backend.url, token);
        await first.sign();
        await first.close();
        online = false;
        session = bob;
        const device = await Device.open(profile, origin.url, backend.url, token);
        await device.offline(true);
        await device.page.evaluate(() => globalThis.typist.sign(true));
        await pause(500);
        device.kill(2_000);
        await pause(300);
        device.page.evaluate((to) => globalThis.typist.add(to), run).catch(() => undefined);
        await pause(500);
        const staged = await device.stages(run);
        await device.close();
        if (staged !== 1 || (await landed(ada, run)) !== 0)
          throw new Error(`carried: ${run} was not left to the stage alone`);
        online = true;
        session = ada;
        const again = await Device.open(profile, origin.url, backend.url, () => ada.token());
        await again.sign();
        await pause(SETTLE);
        const [rows, others, kept] = [
          await landed(ada, run),
          await landed(bob, run),
          await again.stages(run),
        ];
        await again.close();
        gate(
          "call made under another account's failing source never runs as the store's account",
          rows === 0,
          `landed as the store's account ${rows}, as the source's ${others}, staged ${kept}`,
        );
      }
      // Ada's page calls while its token is held, then signs out before the token comes: the call
      // is stamped signed out and runs behind the signed-out install
      // (docs/spec/storage/stage.yaml, Stamped; docs/spec/runtime/tabs.yaml, Suspended).
      {
        const run = "cleared";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        const device = await Device.open(profile, origin.url, backend.url, async () => {
          await new Promise(() => undefined);
          return "";
        });
        await device.page.evaluate(() => globalThis.typist.sign(true));
        const answer = device.page.evaluate((to) => globalThis.typist.add(to), run);
        await pause(500);
        await device.signOut();
        const answered = await Promise.race([answer, pause(SETTLE).then(() => "unanswered")]);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "call made before a sign-out runs signed out behind its install",
          answered.includes("NOT_SIGNED_IN") && rows === 0 && staged === 0,
          `${answered}, landed ${rows}, staged ${staged}`,
        );
      }
      // A source that names Bob in each refreshed token, its page's own included.
      {
        const run = "refreshed";
        const profile = await stranded(run);
        const device = await Device.open(profile, origin.url, backend.url, (forced) =>
          (forced ? bob : ada).token(),
        );
        await device.sign();
        await pause(SETTLE);
        const others = await landed(bob, run);
        const [rows, staged] = [await landed(ada, run), await device.stages(run)];
        await device.close();
        gate(
          "call never runs as another account a refreshed token names",
          others === 0 && rows + staged === 1,
          `landed as the other ${others}, as its own ${rows}, staged ${staged}`,
        );
      }
      // A source that answers no token unforced and Ada's when the core asks again forced; the page
      // calls between the two while its worker reads nothing, and dies once Ada's token lands
      // (docs/spec/runtime/kernel.yaml, Admitted; docs/spec/storage/stage.yaml, Stamped).
      {
        const run = "forced";
        const profile = mkdtempSync(join(tmpdir(), "carried-"));
        scratch.push(profile);
        let release = (): void => undefined;
        const held = new Promise<void>((done) => {
          release = done;
        });
        const device = await Device.open(profile, origin.url, backend.url, async (forced) => {
          if (!forced) return "";
          await held;
          return await ada.token();
        });
        await device.page.evaluate(() => globalThis.typist.sign(true));
        await pause(500);
        device.kill(2_000);
        await pause(300);
        device.page.evaluate((to) => globalThis.typist.add(to), run).catch(() => undefined);
        await pause(200);
        release();
        await pause(300);
        const staged = await device.stages(run);
        await device.close();
        if (staged !== 1 || (await landed(ada, run)) !== 0)
          throw new Error(`carried: ${run} was not left to the stage alone`);
        const again = await Device.open(profile, origin.url, backend.url, () => ada.token());
        await again.sign();
        await pause(SETTLE);
        const [rows, kept] = [await landed(ada, run), await again.stages(run)];
        const others = await landed(bob, run);
        await again.close();
        gate(
          "call made while a forced read is asked runs as the account it names",
          rows === 1 && kept === 0,
          `landed as its own ${rows}, as the other ${others}, staged ${kept}`,
        );
      }
      return {
        harness: "carried",
        output: gates.join("\n"),
        code: passing ? 0 : 1,
        prints: "gates",
      };
    } finally {
      origin.close();
      await backend.close();
      for (const dir of scratch) rmSync(dir, { recursive: true, force: true });
    }
  }
}
