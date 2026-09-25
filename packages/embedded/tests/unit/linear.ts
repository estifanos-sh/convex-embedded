import { expect, test } from "vitest";

import { WasmInstance } from "../../src/browser/instance";
import { Writer } from "../../src/storage/writer";

/**
 * The browser module's call boundary copies each request into linear memory once and each reply
 * out once, so the bytes a call copies are its payload's, at every size. The module is faked: a
 * bump allocator over a real memory, answering every call with its request behind the ok status.
 */
function echoing(): WasmInstance {
  const memory = new WebAssembly.Memory({ initial: 64, maximum: 64, shared: true });
  let end = 8;
  const exports: Record<string, (...args: number[]) => number> = {
    binding_alloc: (length) => {
      const block = end;
      end += length + 8;
      return block;
    },
    binding_release: () => 0,
    store_call: (_handle, block, length) => {
      const request = new Uint8Array(memory.buffer, block, length);
      const reply = end;
      new DataView(memory.buffer).setUint32(reply, length + 1, true);
      new Uint8Array(memory.buffer)[reply + 4] = 0;
      new Uint8Array(memory.buffer).copyWithin(reply + 5, request.byteOffset, block + length);
      end += length + 5;
      return reply;
    },
  };
  for (const name of [
    "binding_contract_id",
    "contract_id",
    "store_open",
    "store_close",
    "remote_run",
    "transport_frame",
    "transport_closed",
    "transport_wake",
    "host_next",
    "host_reply",
    "job_run",
  ]) {
    exports[name] = () => 0;
  }
  return WasmInstance.decode({ exports }, memory);
}

test("a call copies its request in and its reply out once, at every payload size", () => {
  const instance = echoing();
  const request = (size: number) => {
    const out = new Writer();
    out.bytes(new Uint8Array(size));
    return out.finish();
  };
  for (const size of [100, 1_000, 10_000]) {
    const bytes = request(size);
    const before = instance.copied;
    const reply = instance.reply(instance.exports.store_call(1, instance.put(bytes), bytes.length));
    expect(reply).toHaveLength(bytes.length + 1);
    expect(instance.copied - before, `bytes copied for a ${size}-byte payload`).toBe(
      2 * bytes.length + 1,
    );
  }
});
