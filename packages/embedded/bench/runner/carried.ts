import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { Backend } from "../../../../tools/backend.ts";
import { Application } from "./application.ts";
import { Device, pause, Session } from "./device.ts";
import { Origin } from "./origin.ts";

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

  async run(): Promise<boolean> {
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
      let held = true;
      const gate = (name: string, passed: boolean, saw: string): void => {
        held &&= passed;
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

      // One token source that names Ada in its first token and Bob in each later one.
      {
        const run = "renamed";
        const profile = await stranded(run);
        let asked = 0;
        const device = await Device.open(profile, origin.url, backend.url, () =>
          (asked++ === 0 ? ada : bob).token(),
        );
        await device.sign();
        await pause(SETTLE);
        const others = await landed(bob, run);
        const rows = await landed(ada, run);
        const staged = await device.stages(run);
        await device.close();
        gate(
          "call never runs as the account its token source came to name",
          others === 0 && rows + staged === 1,
          `landed as the other ${others}, as its own ${rows}, staged ${staged}, tokens read ${asked}`,
        );
      }
      return held;
    } finally {
      origin.close();
      await backend.close();
      for (const dir of scratch) rmSync(dir, { recursive: true, force: true });
    }
  }
}
