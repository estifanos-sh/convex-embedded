import { expect, test, vi } from "vitest";

import { createEditorField } from "./editor.fixture";
import { bodyOpenPhase, type BodyController } from "../src/lib/body-controller";
import type { EditorStatus } from "../src/lib/editor";
import { openBodyController } from "./testkit/editor";

const initial: Parameters<typeof openBodyController>[0]["initial"] = [
  {
    id: "p",
    type: "paragraph",
    props: { backgroundColor: "default", textAlignment: "left", textColor: "default" },
    content: [{ type: "text", text: "Draft", styles: {} }],
    children: [],
  },
];

test("body controller opens once, forwards lifecycle, and rejects use after close", async () => {
  const model = createEditorField();
  const field = model.bind();
  const close = vi.fn(() => field.close());
  const tracked = { ...field, close };
  const replacements: unknown[] = [];
  const open = vi.fn(async () => tracked);
  const controller = openBodyController({
    initial,
    open,
    replace: (document) => {
      replacements.push(document);
      return {} as never;
    },
  });

  const first = controller.open();
  const second = controller.open();
  expect(first).toBe(second);
  await first;
  expect(open).toHaveBeenCalledOnce();
  expect(replacements).toHaveLength(1);
  expect(controller.status()?.lifecycle).toBe("ready");

  await controller.flush();

  await controller.close();
  expect(close).toHaveBeenCalledOnce();
  expect(controller.status()).toBeNull();
  await expect(controller.open()).rejects.toThrow("closed");
  await expect(controller.flush()).rejects.toThrow("closed");
});

test("body controller forwards ready editor operations", async () => {
  const apply = vi.fn(async (_transaction: Parameters<BodyController["apply"]>[0]) => undefined);
  const flush = vi.fn(async () => undefined);
  const flushCommits = vi.fn(async () => undefined);
  const close = vi.fn(async () => undefined);
  const status = vi.fn(() => ({
    dirty: false,
    error: null,
    lifecycle: "ready" as const,
    refused: 0,
    saving: false,
  }));
  const subscribe = vi.fn(() => () => undefined);
  const bind = vi.fn(async () => ({ apply, close, flush, flushCommits, status, subscribe }));
  const controller = openBodyController({
    bind,
    initial,
    open: vi.fn(async () => ({}) as never),
    replace: () => ({}) as never,
  });
  const transaction = {} as Parameters<BodyController["apply"]>[0];

  await controller.open();
  await controller.apply(transaction);
  await controller.flush();
  await controller.flushCommits();

  expect(apply).toHaveBeenCalledWith(transaction);
  expect(flush).toHaveBeenCalledOnce();
  expect(flushCommits).toHaveBeenCalledOnce();
});

test("body controller deduplicates equivalent status emissions and preserves transitions", async () => {
  let current: EditorStatus = {
    dirty: false,
    error: null,
    lifecycle: "ready",
    refused: 0,
    saving: false,
  };
  let emit: ((status: typeof current) => void) | undefined;
  const binding = {
    apply: vi.fn(async () => undefined),
    close: vi.fn(async () => {
      current = { ...current, lifecycle: "closed" };
      emit?.(current);
    }),
    flush: vi.fn(async () => undefined),
    flushCommits: vi.fn(async () => undefined),
    status: vi.fn(() => current),
    subscribe: vi.fn((listener: (status: typeof current) => void) => {
      emit = listener;
      listener(current);
      return () => {
        emit = undefined;
      };
    }),
  };
  const controller = openBodyController({
    bind: vi.fn(async () => binding),
    initial,
    open: vi.fn(async () => ({}) as never),
    replace: () => ({}) as never,
  });
  const statuses: ReturnType<typeof controller.status>[] = [];
  controller.subscribe(() => {
    throw new Error("listener failed");
  });
  let stopReentrant: () => void = () => {};
  const unsubscribeReentrant = controller.subscribe(() => stopReentrant());
  stopReentrant = unsubscribeReentrant;
  controller.subscribe((status) => statuses.push(status));

  await controller.open();
  const ready = controller.status();
  emit?.({ dirty: false, error: null, lifecycle: "ready", refused: 0, saving: false });
  emit?.({ dirty: false, error: null, lifecycle: "ready", refused: 0, saving: false });
  expect(statuses).toHaveLength(2);
  expect(controller.status()).toBe(ready);

  current = { dirty: true, error: null, lifecycle: "ready", refused: 0, saving: false };
  emit?.(current);
  expect(statuses).toHaveLength(3);
  expect(controller.status()).not.toBe(ready);

  current = {
    dirty: true,
    error: { code: "write", message: "write failed" },
    lifecycle: "ready",
    refused: 1,
    saving: false,
  };
  emit?.(current);
  emit?.({ ...current });
  expect(statuses).toHaveLength(4);

  await controller.close();
  expect(statuses).toHaveLength(6);
  expect(statuses[4]?.lifecycle).toBe("closed");
  expect(statuses[5]).toBeNull();
  expect(controller.status()).toBeNull();
});

test("a failed field open is terminal for its attempt without remaining busy", async () => {
  const open = vi.fn(async () => {
    throw new Error("Field open failed");
  });
  const controller = openBodyController({
    initial,
    open,
    replace: () => ({}) as never,
  });

  const first = controller.open();
  const second = controller.open();
  expect(first).toBe(second);
  const firstFailure = expect(first).rejects.toThrow("Field open failed");
  const secondFailure = expect(second).rejects.toThrow("Field open failed");
  await Promise.all([firstFailure, secondFailure]);
  expect(open).toHaveBeenCalledOnce();
  expect(
    bodyOpenPhase({
      failedKey: "document:0",
      openedKey: null,
      sessionKey: "document:0",
    }),
  ).toBe("failed");
  await controller.close();
});

test("body controller closes a field that resolves after release begins", async () => {
  const model = createEditorField();
  const field = model.bind();
  const close = vi.fn(() => field.close());
  const tracked = { ...field, close };
  let resolve!: (field: typeof tracked) => void;
  const controller = openBodyController({
    initial,
    open: () => new Promise((done) => (resolve = done)),
    replace: () => ({}) as never,
  });

  const opening = controller.open();
  const closing = controller.close();
  resolve(tracked);
  await opening;
  await closing;
  expect(close).toHaveBeenCalledOnce();
});
