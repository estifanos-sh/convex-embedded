import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { WasmAddon } from "../../src/browser/addon";
import { WasmInstance } from "../../src/browser/instance";
import { EmbeddedError } from "../../src/lib/error";
import { Writer } from "../../src/storage/writer";
import { settings } from "../testkit/merge/history";

/**
 * The browser module aborts on a panic: the call into it traps, and its memory holds whatever the
 * panic left. The call that trapped settles `EMBEDDED_INVARIANT` naming the panic, every call still
 * waiting on the module and every later call settle `EMBEDDED_STORE_ENDED` without entering it
 * again, and a thread's trap ends it the same way. The module is faked: a bump allocator over a
 * real memory, answering each store call with an empty ok reply and the replication run as
 * pending.
 */
class Module {
  readonly memory = new WebAssembly.Memory({ initial: 4, maximum: 4, shared: true });
  readonly stderr: string[] = [];
  /** Calls that entered the module. */
  entered = 0;
  /** The next store call panics, writing this to stderr; an exhausted memory aborts the same way. */
  armed: string | undefined;
  private end = 8;

  instance(): WasmInstance {
    const exports: Record<string, (...args: number[]) => number> = {
      binding_alloc: (length) => this.alloc(length),
      binding_release: () => 0,
      store_open: () => {
        const out = new Writer();
        out.byte(0);
        out.u32(1);
        return this.leave(out.finish());
      },
      store_call: () => {
        if (this.armed !== undefined) {
          this.stderr.push(this.armed);
          throw new WebAssembly.RuntimeError("unreachable");
        }
        return this.leave(new Uint8Array([0]));
      },
      remote_run: () => {
        const out = new Writer();
        out.byte(2);
        out.u32(7);
        return this.leave(out.finish());
      },
      transport_frame: () => 1,
      host_next: () => 0,
    };
    for (const name of [
      "binding_contract_id",
      "contract_id",
      "store_close",
      "transport_closed",
      "transport_wake",
      "host_reply",
      "job_run",
    ]) {
      exports[name] = () => 0;
    }
    const counted = Object.fromEntries(
      Object.entries(exports).map(([name, run]) => [
        name,
        (...args: number[]) => {
          this.entered += 1;
          return run(...args);
        },
      ]),
    );
    return WasmInstance.decode({ exports: counted }, this.memory, () => this.stderr.join("\n"));
  }

  private alloc(length: number): number {
    const block = this.end;
    this.end += length + 8;
    return block;
  }

  private leave(reply: Uint8Array): number {
    const block = this.alloc(reply.length + 4);
    new DataView(this.memory.buffer).setUint32(block, reply.length, true);
    new Uint8Array(this.memory.buffer).set(reply, block + 4);
    return block;
  }
}

type Call = "call" | "sync" | "frame" | "wake" | "close";
const CALLS: readonly Call[] = ["call", "sync", "frame", "wake", "close"];

async function run(addon: WasmAddon, kind: Call): Promise<unknown> {
  switch (kind) {
    case "call":
      return addon.call(new Uint8Array([1]));
    case "sync":
      return addon.callSync(new Uint8Array([1]));
    case "frame":
      return addon.transportFrame("{}");
    case "wake":
      return addon.transportWake();
    case "close":
      return addon.close();
  }
}

async function code(settle: () => Promise<unknown>): Promise<string> {
  try {
    await settle();
    return "ok";
  } catch (error) {
    return error instanceof EmbeddedError ? error.code : String(error);
  }
}

test("a trap answers its call as an invariant and every other call as ended", async () => {
  await hegel.testAsync(async (tc) => {
    const module = new Module();
    const instance = module.instance();
    const addon = WasmAddon.open(instance, "store");
    for (const kind of tc.draw(gs.arrays(gs.sampledFrom(CALLS.slice(0, 4)), { maxSize: 4 }))) {
      expect(await code(() => run(addon, kind))).toBe("ok");
    }
    const running = code(() => addon.remoteRun());

    if (tc.draw(gs.booleans())) {
      const panic = tc.draw(
        gs.sampledFrom([
          "panicked at crates/merge/src/lib.rs: attempt to add with overflow",
          "memory allocation of 1048576 bytes failed",
        ]),
      );
      module.armed = panic;
      let message = "";
      try {
        addon.callSync(new Uint8Array([1]));
      } catch (error) {
        expect(error instanceof EmbeddedError && error.code).toBe("EMBEDDED_INVARIANT");
        message = error instanceof Error ? error.message : "";
      }
      expect(message).toContain(panic);
    } else {
      instance.end("RuntimeError: unreachable");
    }
    expect(await running).toBe("EMBEDDED_STORE_ENDED");

    const entered = module.entered;
    for (const kind of tc.draw(gs.arrays(gs.sampledFrom(CALLS), { minSize: 1, maxSize: 5 }))) {
      expect(await code(() => run(addon, kind))).toBe("EMBEDDED_STORE_ENDED");
    }
    expect(module.entered).toBe(entered);
  }, settings(40));
});
