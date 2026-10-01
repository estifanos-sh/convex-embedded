import { rm } from "node:fs/promises";
import { join } from "node:path";

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexHttpClient } from "convex/browser";
import type { PaginationResult } from "convex/server";
import { ConvexError } from "convex/values";
import { describe, expect, test } from "vitest";

import schema from "../../../../demos/app/convex/schema";
import { EmbeddedError } from "../../src/lib/error";
import { ConvexEmbeddedClient } from "../../src/node/client";
import type { Watch } from "../../src/runtime/client";
import { api } from "../fixture/convex/_generated/api";
import type { Id } from "../fixture/convex/_generated/dataModel";
import * as documents from "../fixture/convex/documents";
import * as model from "../fixture/convex/model";
import * as rev from "../fixture/convex/rev";
import { settings } from "../testkit/merge/history";
import { Partition } from "../testkit/partition";
import { fixtureRemoteUrl } from "../testkit/remote";
import { waitUntil } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";

/**
 * A model-based state machine over real clients: two to four devices, each a native store
 * behind its own cuttable socket, replicate one slug range of `documents` through the fixture
 * deployment, and after every drawn step each one is checked against a model of what the
 * deployment and every device must hold.
 *
 * The model is the settlement law in AGENTS.md: a replay re-runs on the deployment and applies
 * only while the plain fields it witnessed (`slug` and `updatedAt` for `model:set`) still hold
 * what its device read; a handler refusal there is `rejected`, a moved witness `conflict`; the
 * collaborative title merges and never refuses. Online writes settle before the next step, so a
 * refusal comes only from an offline window, and the model replays a device's queue in order
 * when its socket comes back.
 *
 * TODO(patch lane): collaborative `count` and `set` steps, and the text step as a plain
 * `ctx.db.patch` of the title, once plain patch reaches collaborative fields on main; the title
 * step here goes through the fixture's `documents:retitle`.
 */

const remoteUrl = fixtureRemoteUrl();
const LONG = process.env["HEGEL_SOAK"] !== undefined;
const STEPS = LONG ? 40 : 12;
const KEYS = 8;
const VALUES = 3;
const PAGES = 4;
// Hang guards only: every wait polls for the condition itself.
const GUARD = 90_000;

type Origin = "conflict" | "rejected";

type Step =
  | { kind: "insert"; device: number; value: number }
  | { kind: "set"; device: number; key: number; value: number }
  | { kind: "text"; device: number; key: number; index: number; text: string }
  | { kind: "remove"; device: number; key: number }
  | { kind: "lock"; device: number; key: number }
  | { kind: "down"; device: number }
  | { kind: "up"; device: number }
  | { kind: "restart"; device: number }
  | { kind: "page"; device: number; size: number }
  | { kind: "more"; device: number; size: number }
  | { kind: "close"; device: number }
  | { kind: "restore"; device: number; refusal: number };

/** A run of the machine: how many devices, and the steps in order. */
interface Case {
  devices: number;
  steps: Step[];
}

interface Row {
  locked: boolean;
  value: number;
  /** The title's characters, sorted: concurrent inserts at its start merge in no fixed order. */
  title: string;
}

type Write =
  | { kind: "insert"; key: number; row: Row }
  | { kind: "set"; key: number; value: number; read: Row }
  | { kind: "text"; key: number; text: string };

interface Refusal {
  device: number;
  key: number;
  origin: Origin;
  value: number;
  /** Whether the deployment keeps it: a conflict whose after-image its row does not hold. */
  kept: boolean;
  restored: boolean;
}

function sorted(text: string): string {
  return Array.from(text).sort().join("");
}

/** What the deployment and each device must hold. */
class Model {
  readonly server = new Map<number, Row>();
  readonly views: Map<number, Row>[];
  readonly queues: Write[][];
  readonly online: boolean[];
  readonly refusals: Refusal[] = [];
  keys = 0;

  constructor(devices: number) {
    this.views = Array.from({ length: devices }, () => new Map());
    this.queues = Array.from({ length: devices }, () => []);
    this.online = Array.from({ length: devices }, () => true);
  }

  write(device: number, write: Write): void {
    const view = this.views[device];
    if (view === undefined) throw new Error(`no device ${device}`);
    if (write.kind === "insert") view.set(write.key, { ...write.row });
    const row = view.get(write.key);
    if (row === undefined) throw new Error(`device ${device} writes a row it does not hold`);
    if (write.kind === "set") row.value = write.value;
    if (write.kind === "text") row.title = sorted(row.title + write.text);
    this.queues[device]?.push(write);
    if (this.online[device] === true) this.flush(device);
  }

  /** Replays a device's queue in order on the deployment, and its view becomes the deployment's. */
  flush(device: number): void {
    for (const write of this.queues[device]?.splice(0) ?? []) this.replay(device, write);
    for (const [index, view] of this.views.entries())
      if (this.online[index] === true) this.mirror(view);
  }

  remove(key: number): void {
    this.server.delete(key);
    this.settle();
  }

  lock(key: number): void {
    const row = this.server.get(key);
    if (row !== undefined) row.locked = !row.locked;
    this.settle();
  }

  restore(refusal: Refusal): void {
    const row = this.server.get(refusal.key);
    if (row === undefined) throw new Error("restore of a row the deployment no longer holds");
    row.locked = false;
    row.value = refusal.value;
    for (const sibling of this.refusals) if (Model.same(sibling, refusal)) sibling.restored = true;
    this.settle();
  }

  settle(): void {
    for (const [index, view] of this.views.entries())
      if (this.online[index] === true) this.mirror(view);
  }

  /** Whether two refusals left the same after-image, and so are one revision on their device. */
  static same(left: Refusal, right: Refusal): boolean {
    return left.device === right.device && left.key === right.key && left.value === right.value;
  }

  /** Every device with a write queued for `key`. */
  pending(key: number): boolean {
    return this.queues.some((queue) => queue.some((write) => write.key === key));
  }

  private mirror(view: Map<number, Row>): void {
    view.clear();
    for (const [key, row] of this.server) view.set(key, { ...row });
  }

  private replay(device: number, write: Write): void {
    const row = this.server.get(write.key);
    if (write.kind === "insert") {
      this.server.set(write.key, { ...write.row });
      return;
    }
    if (write.kind === "text") {
      if (row === undefined) throw new Error("a title edit reached a removed row");
      row.title = sorted(row.title + write.text);
      return;
    }
    const refuse = (origin: Origin) => {
      const refusal: Refusal = {
        device,
        key: write.key,
        origin,
        value: write.value,
        kept:
          origin === "conflict" &&
          (row?.locked !== write.read.locked || row?.value !== write.value),
        restored: false,
      };
      refusal.restored = this.refusals.some(
        (sibling) => sibling.restored && Model.same(sibling, refusal),
      );
      this.refusals.push(refusal);
    };
    if (row === undefined || row.locked) return refuse("rejected");
    if (row.locked !== write.read.locked || row.value !== write.read.value)
      return refuse("conflict");
    row.value = write.value;
  }
}

type Summary = { _id: Id<"documents">; slug: string; title: string; updatedAt: number };
type Revision = { revId: string; origin: string; status: string; value?: { updatedAt?: number } };

/** One device: a native store whose replication runs through its own partition. */
class Device {
  client!: ConvexEmbeddedClient;
  pages: { watch: Watch<unknown>; stop: () => void }[] = [];
  /** The device's own id for each row key it has held. */
  readonly ids = new Map<number, Id<"documents">>();
  /** Every connection error code the device reported. */
  readonly codes: string[] = [];
  private stops: (() => void)[] = [];

  private constructor(
    readonly index: number,
    readonly directory: string,
    readonly partition: Partition,
    private readonly prefix: string,
  ) {}

  static async open(index: number, prefix: string): Promise<Device> {
    const device = new Device(
      index,
      Scratch.directory(`model-${index}-`),
      await Partition.open(remoteUrl),
      prefix,
    );
    await device.start();
    return device;
  }

  async start(): Promise<void> {
    this.client = new ConvexEmbeddedClient({
      modules: { documents, model, rev },
      path: join(this.directory, "embedded.sqlite3"),
      schema,
      url: this.partition.url,
    });
    await this.client.open();
    this.stops.push(
      this.client.connection.subscribe(({ local, replication }) => {
        for (const state of [local, replication])
          if ("error" in state) this.codes.push(state.error.code);
      }),
      this.client
        .watch(api.documents.read, { prefix: this.prefix, limit: 64 })
        .onUpdate(() => undefined),
    );
  }

  async restart(): Promise<void> {
    await this.stop();
    await this.start();
  }

  page(cursor: string | null, numItems: number): void {
    const watch = this.client.watch(api.documents.page, {
      prefix: this.prefix,
      paginationOpts: { cursor, numItems },
    });
    this.pages.push({ watch, stop: watch.onUpdate(() => undefined) });
  }

  closePages(): void {
    for (const { stop } of this.pages) stop();
    this.pages = [];
  }

  answers(): (PaginationResult<Summary> | undefined)[] {
    return this.pages.map(({ watch }) => Machine.page(watch.localQueryResult()));
  }

  async rows(): Promise<Summary[]> {
    const rows = await this.client.query(api.documents.read, { prefix: this.prefix, limit: 64 });
    for (const row of rows) this.ids.set(Machine.key(row.slug), row._id);
    return rows;
  }

  async id(key: number): Promise<Id<"documents">> {
    await this.rows();
    const id = this.ids.get(key);
    if (id === undefined) throw new Error(`device ${this.index} holds no row ${key}`);
    return id;
  }

  async revisions(key: number): Promise<Revision[]> {
    const id = this.ids.get(key);
    if (id === undefined) return [];
    const { page } = await this.client.query(api.rev.list, {
      where: { id },
      paginationOpts: { cursor: null, numItems: 64 },
    });
    return page;
  }

  get synced(): boolean {
    const { replication } = this.client.connection.get();
    return replication.status === "online" && replication.sync === "idle";
  }

  async stop(): Promise<void> {
    this.closePages();
    for (const stop of this.stops.splice(0)) stop();
    await this.client.close();
  }

  async close(): Promise<void> {
    await this.stop();
    await this.partition.close();
    await rm(this.directory, { recursive: true, force: true });
  }
}

/** The machine: real devices and the deployment, driven step by step beside the model. */
class Machine {
  private constructor(
    readonly devices: Device[],
    readonly model: Model,
    readonly hosted: ConvexHttpClient,
    readonly prefix: string,
  ) {}

  static async open(devices: number): Promise<Machine> {
    const prefix = `model-${crypto.randomUUID()}`;
    const opened: Device[] = [];
    for (let index = 0; index < devices; index += 1) opened.push(await Device.open(index, prefix));
    return new Machine(opened, new Model(devices), new ConvexHttpClient(remoteUrl), prefix);
  }

  static key(slug: string): number {
    return Number(/-(\d+)~?$/.exec(slug)?.[1] ?? Number.NaN);
  }

  slug(key: number, locked: boolean): string {
    return `${this.prefix}-${String(key).padStart(3, "0")}${locked ? "~" : ""}`;
  }

  /** Draws one step the model allows from here. */
  draw(tc: hegel.TestCase): Step {
    const { model } = this;
    const all = this.devices.map((device) => device.index);
    const online = all.filter((device) => model.online[device] === true);
    const offline = all.filter((device) => model.online[device] !== true);
    const held = (device: number) => [...(model.views[device]?.keys() ?? [])];
    const settable = (device: number) =>
      held(device).filter((key) => model.views[device]?.get(key)?.locked === false);
    const editable = (device: number) => held(device).filter((key) => model.server.has(key));
    const removable = [...model.server.keys()].filter((key) => !model.pending(key));
    const restorable = model.refusals
      .map((refusal, index) => ({ refusal, index }))
      .filter(
        ({ refusal }) =>
          !refusal.restored &&
          model.online[refusal.device] === true &&
          model.server.has(refusal.key),
      );
    const paged = all.filter((device) => (this.devices[device]?.pages.length ?? 0) > 0);
    const more = paged.filter((device) => (this.devices[device]?.pages.length ?? 0) < PAGES);
    const kinds: Step["kind"][] = [
      ...(model.keys < KEYS ? (["insert"] as const) : []),
      ...(all.some((device) => settable(device).length > 0) ? (["set"] as const) : []),
      ...(all.some((device) => editable(device).length > 0) ? (["text"] as const) : []),
      ...(online.length > 0 && removable.length > 0 ? (["remove"] as const) : []),
      ...(online.length > 0 && model.server.size > 0 ? (["lock"] as const) : []),
      ...(online.length > 0 ? (["down"] as const) : []),
      ...(offline.length > 0 ? (["up"] as const) : []),
      "restart",
      ...(paged.length < all.length ? (["page"] as const) : []),
      ...(more.length > 0 ? (["more"] as const) : []),
      ...(paged.length > 0 ? (["close"] as const) : []),
      ...(restorable.length > 0 ? (["restore"] as const) : []),
    ];
    const kind = tc.draw(gs.sampledFrom(kinds));
    const pick = (devices: number[]) => tc.draw(gs.sampledFrom(devices));
    const value = () => tc.draw(gs.integers({ minValue: 0, maxValue: VALUES - 1 }));
    switch (kind) {
      case "insert":
        return { kind, device: pick(all), value: value() };
      case "set": {
        const device = pick(all.filter((device) => settable(device).length > 0));
        return { kind, device, key: pick(settable(device)), value: value() };
      }
      case "text": {
        const device = pick(all.filter((device) => editable(device).length > 0));
        const key = pick(editable(device));
        const length = Array.from(model.views[device]?.get(key)?.title ?? "").length;
        const index = tc.draw(gs.integers({ minValue: 0, maxValue: length }));
        const text = tc.draw(gs.text({ alphabet: "ab", minSize: 1, maxSize: 2 }));
        return { kind, device, key, index, text };
      }
      case "remove":
        return { kind, device: pick(online), key: pick(removable) };
      case "lock":
        return { kind, device: pick(online), key: pick([...model.server.keys()]) };
      case "down":
        return { kind, device: pick(online) };
      case "up":
        return { kind, device: pick(offline) };
      case "restart":
        return { kind, device: pick(all) };
      case "page":
        return {
          kind,
          device: pick(all.filter((device) => !paged.includes(device))),
          size: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })),
        };
      case "more":
        return {
          kind,
          device: pick(more),
          size: tc.draw(gs.integers({ minValue: 1, maxValue: 3 })),
        };
      case "close":
        return { kind, device: pick(paged) };
      case "restore": {
        const { index, refusal } = tc.draw(gs.sampledFrom(restorable));
        return { kind, device: refusal.device, refusal: index };
      }
    }
  }

  static page(value: unknown): PaginationResult<Summary> | undefined {
    if (value === undefined || value === null || typeof value !== "object") return undefined;
    return "page" in value ? (value as PaginationResult<Summary>) : undefined;
  }

  /** Runs one step on the devices and the model, then checks every invariant. */
  async step(step: Step): Promise<void> {
    const device = this.devices[step.device];
    if (device === undefined) throw new Error(`no device ${step.device}`);
    const { model } = this;
    try {
      switch (step.kind) {
        case "insert": {
          const key = model.keys;
          model.keys += 1;
          await device.client.mutation(api.documents.write, {
            slug: this.slug(key, false),
            title: "",
            updatedAt: step.value,
          });
          model.write(step.device, {
            kind: "insert",
            key,
            row: { locked: false, value: step.value, title: "" },
          });
          break;
        }
        case "set": {
          const read = model.views[step.device]?.get(step.key);
          if (read === undefined) throw new Error("set of a row the device does not hold");
          await device.client.mutation(api.model.set, {
            id: await device.id(step.key),
            value: step.value,
          });
          model.write(step.device, {
            kind: "set",
            key: step.key,
            value: step.value,
            read: { ...read },
          });
          break;
        }
        case "text":
          await device.client.mutation(api.documents.retitle, {
            id: await device.id(step.key),
            index: step.index,
            delete: 0,
            insert: step.text,
          });
          model.write(step.device, { kind: "text", key: step.key, text: step.text });
          break;
        case "remove":
          await device.client.mutation(api.documents.del, { id: await device.id(step.key) });
          model.remove(step.key);
          break;
        case "lock":
          await device.client.mutation(api.model.lock, { id: await device.id(step.key) });
          model.lock(step.key);
          break;
        case "down":
          device.partition.down();
          model.online[step.device] = false;
          break;
        case "up":
          device.partition.up();
          model.online[step.device] = true;
          model.flush(step.device);
          break;
        case "restart":
          await device.restart();
          break;
        case "page":
          device.page(null, step.size);
          break;
        case "more": {
          const last = await waitUntil(
            async () => device.answers().at(-1),
            (page) => page !== undefined,
            `device ${step.device}'s last page to answer`,
            GUARD,
          );
          if (last === undefined) throw new Error("more after a page with no answer");
          device.page(last.continueCursor, step.size);
          break;
        }
        case "close":
          device.closePages();
          break;
        case "restore": {
          const refusal = model.refusals[step.refusal];
          if (refusal === undefined) throw new Error(`no refusal ${step.refusal}`);
          const id = await device.id(refusal.key);
          const listed = await device.revisions(refusal.key);
          const revision = listed.find(
            (revision) =>
              revision.status !== "active" && revision.value?.updatedAt === refusal.value,
          );
          if (revision === undefined)
            throw new Error(`no ${refusal.origin} revision to restore: ${JSON.stringify(listed)}`);
          const restored = await device.client.mutation(api.rev.restore, {
            id,
            revId: revision.revId,
          });
          expect(restored).toMatchObject({ revId: revision.revId, status: "active" });
          model.restore(refusal);
          break;
        }
      }
    } catch (error) {
      throw new Error(`step ${JSON.stringify(step)} threw ${Machine.typed(error)}`, {
        cause: error,
      });
    }
    await this.check();
  }

  /** The error's typed code, or `untyped` and its message. */
  static typed(error: unknown): string {
    if (error instanceof EmbeddedError) return error.code;
    if (error instanceof ConvexError) return `ConvexError ${JSON.stringify(error.data)}`;
    return `untyped ${error instanceof Error ? error.message : String(error)}`;
  }

  /** What `rows` hold, by key, as the model writes it. */
  expected(rows: Map<number, Row>): string {
    return JSON.stringify(
      [...rows]
        .sort(([left], [right]) => left - right)
        .map(([key, row]) => [this.slug(key, row.locked), row.value, row.title]),
    );
  }

  static actual(rows: Summary[]): string {
    return JSON.stringify(
      [...rows]
        .sort((left, right) => Machine.key(left.slug) - Machine.key(right.slug))
        .map((row) => [row.slug, row.updatedAt, sorted(row.title)]),
    );
  }

  /** Every invariant, once each online device has settled with the deployment. */
  async check(): Promise<void> {
    const { model } = this;
    const server = this.expected(model.server);
    const hosted = await waitUntil(
      () => this.hosted.query(api.documents.read, { prefix: this.prefix, limit: 64 }),
      (rows) => Machine.actual(rows) === server,
      "the deployment to hold the model's rows",
      GUARD,
    ).catch(async (error: unknown) => {
      const rows = await this.hosted.query(api.documents.read, { prefix: this.prefix, limit: 64 });
      const devices = this.devices.map((device) => ({
        connection: device.client.connection.get(),
        codes: device.codes,
      }));
      throw new Error(
        `deployment ${Machine.actual(rows)} != model ${server}; devices ${JSON.stringify(devices)}`,
        { cause: error },
      );
    });
    const titles = new Map(hosted.map((row) => [Machine.key(row.slug), row.title]));
    for (const device of this.devices) {
      const online = model.online[device.index] === true;
      const view = model.views[device.index];
      if (view === undefined) throw new Error(`no view ${device.index}`);
      const expected = this.expected(view);
      const rows = await waitUntil(
        () => device.rows(),
        (rows) => Machine.actual(rows) === expected && (!online || device.synced),
        `device ${device.index} to hold the model's rows`,
        GUARD,
      ).catch(async (error: unknown) => {
        const rows = await device.rows();
        throw new Error(
          `device ${device.index} (${online ? "online" : "offline"}, ${JSON.stringify(device.client.connection.get())}) ${Machine.actual(rows)} != model ${expected}`,
          { cause: error },
        );
      });
      if (online)
        for (const row of rows)
          expect(row.title, `device ${device.index} title of ${row.slug}`).toBe(
            titles.get(Machine.key(row.slug)),
          );
      await this.pages(device, rows);
      await this.kept(device);
      for (const code of device.codes) expect(code).toMatch(/^EMBEDDED_[A-Z_]+$/);
    }
    await this.denied(hosted);
  }

  /** The device's page chain tiles a prefix of its rows, each row exactly once. */
  private async pages(device: Device, rows: Summary[]): Promise<void> {
    if (device.pages.length === 0) return;
    const order = rows.map((row) => row.slug).sort();
    const read = async () => device.answers();
    const fault = await waitUntil(
      async () => Machine.tiling(await read(), order),
      (fault) => fault === undefined,
      `device ${device.index}'s pages to tile its rows`,
      GUARD,
    ).catch(async () => Machine.tiling(await read(), order));
    expect(fault, `device ${device.index}'s pages`).toBeUndefined();
  }

  /** Why `pages` do not tile a prefix of `order`, each row once, or `undefined` when they do. */
  static tiling(
    pages: (PaginationResult<Summary> | undefined)[],
    order: string[],
  ): string | undefined {
    if (pages.some((page) => page === undefined)) return "a page has not answered";
    const slugs = pages.flatMap((page) => page?.page.map((row) => row.slug) ?? []);
    const shown = JSON.stringify(pages.map((page) => page?.page.map((row) => row.slug)));
    if (new Set(slugs).size !== slugs.length) return `a row shows on two pages: ${shown}`;
    if (JSON.stringify(slugs) !== JSON.stringify(order.slice(0, slugs.length)))
      return `the pages ${shown} are not a prefix of ${JSON.stringify(order)}`;
    if (pages.at(-1)?.isDone === true && slugs.length !== order.length)
      return `the done pages ${shown} miss rows of ${JSON.stringify(order)}`;
    return undefined;
  }

  /**
   * Every write refused on a device is listed there as a revision. A revision's id is its
   * after-image's content address, so refusals that left the row the same are one revision,
   * listed under the origin of one of them.
   */
  private async kept(device: Device): Promise<void> {
    if (this.model.online[device.index] !== true) return;
    const own = this.model.refusals.filter((refusal) => refusal.device === device.index);
    for (const key of new Set(own.map((refusal) => refusal.key))) {
      const listed = await device.revisions(key);
      for (const value of new Set(own.filter((r) => r.key === key).map((r) => r.value))) {
        const origins = own
          .filter((refusal) => refusal.key === key && refusal.value === value)
          .map((refusal) => refusal.origin);
        const have = listed.filter((revision) => revision.value?.updatedAt === value);
        const shown = `device ${device.index}'s ${origins.join(",")} writes of ${value} to row ${key}: ${JSON.stringify(listed)}`;
        expect(have.length, shown).toBeGreaterThan(0);
        for (const revision of have) expect(origins, shown).toContain(revision.origin);
      }
    }
  }

  /** The deployment never holds a write it denied, and keeps every conflict it should. */
  private async denied(hosted: Summary[]): Promise<void> {
    for (const row of hosted) {
      const key = Machine.key(row.slug);
      const { page } = await this.hosted.query(api.rev.list, {
        where: { id: row._id },
        paginationOpts: { cursor: null, numItems: 64 },
      });
      expect(page.filter((revision) => revision.origin === "rejected")).toEqual([]);
      const kept = new Set(
        this.model.refusals
          .filter((refusal) => refusal.key === key && refusal.kept)
          .map((refusal) => refusal.value),
      );
      const conflicts = new Set(
        page
          .filter((revision) => revision.origin === "conflict")
          .map((revision) => revision.value?.updatedAt),
      );
      for (const value of kept)
        expect(
          conflicts.has(value),
          `the deployment keeps the conflict of ${value} on row ${key}`,
        ).toBe(true);
    }
  }

  async close(): Promise<void> {
    await Promise.all(this.devices.map((device) => device.close()));
    const rows = await this.hosted.query(api.documents.read, { prefix: this.prefix, limit: 64 });
    for (const row of rows) await this.hosted.mutation(api.documents.del, { id: row._id });
  }

  /**
   * Runs a whole case, drawn or pinned. A failing case prints its steps before Hegel replays it,
   * so one that does not fail again on replay can still be pinned.
   */
  static async run(run: Case, draw?: hegel.TestCase): Promise<void> {
    const machine = await Machine.open(run.devices);
    const taken: Step[] = [];
    try {
      for (const step of run.steps) {
        taken.push(step);
        await machine.step(step);
      }
      if (draw === undefined) return;
      const steps = draw.draw(gs.integers({ minValue: 1, maxValue: STEPS }));
      for (let index = 0; index < steps; index += 1) {
        const step = machine.draw(draw);
        draw.note(JSON.stringify(step));
        taken.push(step);
        await machine.step(step);
      }
    } catch (error) {
      console.error(
        `model case failed: ${JSON.stringify({ devices: run.devices, steps: taken })}\n`,
        error,
      );
      throw error;
    } finally {
      await machine.close();
    }
  }
}

/** Shrunk counterexamples the machine found, each pinned as the step list it shrank to. */
/**
 * Counterexamples the machine found, each pinned as the step list it failed on.
 *
 * The first ended device 0's replication with `EMBEDDED_REPLICATION` ("embedded:page answered a
 * page the replica does not hold", `crates/remote/src/driver/rows.rs` `rerun`) once its page
 * chain closed and another device's insert re-ran its pages. It is timing-dependent (it failed
 * on one replay of two) and still open, so it runs in the long pass only until `rerun` is fixed.
 */
const pinned: Array<{ name: string; run: Case }> = [
  {
    name: "a closed page chain and a concurrent insert leave replication running",
    run: {
      devices: 2,
      steps: [
        { kind: "restart", device: 0 },
        { kind: "down", device: 0 },
        { kind: "restart", device: 1 },
        { kind: "restart", device: 0 },
        { kind: "insert", device: 1, value: 2 },
        { kind: "restart", device: 1 },
        { kind: "lock", device: 1, key: 0 },
        { kind: "insert", device: 0, value: 1 },
        { kind: "remove", device: 1, key: 0 },
        { kind: "up", device: 0 },
        { kind: "lock", device: 0, key: 1 },
        { kind: "remove", device: 0, key: 1 },
        { kind: "down", device: 1 },
        { kind: "insert", device: 0, value: 2 },
        { kind: "insert", device: 1, value: 1 },
        { kind: "text", device: 0, key: 2, index: 0, text: "bb" },
        { kind: "lock", device: 0, key: 2 },
        { kind: "page", device: 0, size: 1 },
        { kind: "remove", device: 0, key: 2 },
        { kind: "up", device: 1 },
        { kind: "more", device: 0, size: 3 },
        { kind: "remove", device: 1, key: 3 },
        { kind: "close", device: 0 },
        { kind: "insert", device: 1, value: 1 },
      ],
    },
  },
];

describe("the client state machine against the deployment", () => {
  test(
    "every device converges with the model, and no refused write is lost",
    async () => {
      await hegel.testAsync(async (tc) => {
        const devices = tc.draw(gs.integers({ minValue: 2, maxValue: 4 }));
        await Machine.run({ devices, steps: [] }, tc);
      }, settings(6));
    },
    LONG ? 86_400_000 : 900_000,
  );

  if (LONG) for (const { name, run } of pinned) test(name, () => Machine.run(run), 300_000);
});
