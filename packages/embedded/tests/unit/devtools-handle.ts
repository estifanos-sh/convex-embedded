import { expect, test, vi } from "vitest";

const state = vi.hoisted(() => {
  const cores: Array<{ mount: ReturnType<typeof vi.fn>; unmount: ReturnType<typeof vi.fn> }> = [];
  const values = { unmountError: "Devtools is not mounted" };
  class Core {
    readonly mount = vi.fn();
    readonly unmount = vi.fn(() => {
      throw new Error(values.unmountError);
    });

    constructor(_init: unknown) {
      cores.push(this);
    }
  }
  return { Core, cores, values };
});

vi.mock("@tanstack/devtools", () => ({ TanStackDevtoolsCore: state.Core }));

import { mountEmbeddedDevtools } from "../../src/devtools";

function mountHandle() {
  const remove = vi.fn();
  const host = { remove } as unknown as HTMLDivElement;
  const target = { append: vi.fn() } as unknown as HTMLElement;
  vi.stubGlobal("document", {
    body: target,
    createElement: vi.fn(() => host),
  });
  return { handle: mountEmbeddedDevtools({} as never, { target }), remove };
}

test("public unmount is idempotent when the core mount failed", () => {
  state.cores.length = 0;
  state.values.unmountError = "Devtools is not mounted";
  const { handle, remove } = mountHandle();
  handle.unmount();
  handle.unmount();

  expect(state.cores).toHaveLength(1);
  expect(state.cores[0]!.mount).toHaveBeenCalledTimes(1);
  expect(state.cores[0]!.unmount).toHaveBeenCalledTimes(1);
  expect(remove).toHaveBeenCalledTimes(1);
  vi.unstubAllGlobals();
});

test("public unmount finishes host cleanup before rethrowing an unrelated core error", () => {
  state.cores.length = 0;
  state.values.unmountError = "core cleanup failed";
  const { handle, remove } = mountHandle();

  expect(() => handle.unmount()).toThrow("core cleanup failed");
  handle.unmount();

  expect(state.cores[0]!.unmount).toHaveBeenCalledTimes(1);
  expect(remove).toHaveBeenCalledTimes(1);
  vi.unstubAllGlobals();
});
