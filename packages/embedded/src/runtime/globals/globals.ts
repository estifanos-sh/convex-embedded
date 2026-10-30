import type { Port } from "../context/port";
import type { Engine } from "../engine";
import { Blobs } from "./blobs";
import { Clone } from "./clone";
import { Console } from "./console";
import { Cryptography } from "./crypto";
import { Errors } from "./errors";
import { Events } from "./events";
import { Fetch } from "./fetch";
import { Hooks } from "./hooks";
import { Locales } from "./intl";
import { Performances } from "./performance";
import { Process } from "./process";
import { Streams } from "./streams";
import { Syscalls } from "./syscalls";
import { Temporals } from "./temporal";
import { Encoding } from "./text";
import { Timers } from "./timers";
import { Urls } from "./url";
import { Weak } from "./weak";

/**
 * The global object as Convex's runtime shapes it before an application module runs
 * (`npm-packages/udf-runtime/src/setup.ts` in convex-backend): the web platform's classes and
 * functions it documents (<https://docs.convex.dev/functions/runtimes>), its deterministic
 * `Date`, `Math.random` and `performance`, and none of what it leaves out. Each area installs
 * itself from its own file; QuickJS's own globals Convex lacks are removed.
 */
export class Globals {
  constructor(
    readonly engine: Engine,
    readonly port: Port,
  ) {}

  install(): void {
    const global = globalThis;
    // Convex's runtime defines `self` as the global object and no `global`, and has no
    // `queueMicrotask`; QuickJS defines `queueMicrotask`.
    Reflect.deleteProperty(global, "queueMicrotask");
    Object.defineProperty(global, "self", {
      value: global,
      writable: true,
      enumerable: true,
      configurable: true,
    });
    // Convex's order (`udf-runtime/src/setup.ts`): later areas build on earlier ones.
    new Weak(this).install();
    new Urls(this).install();
    new Cryptography(this).install();
    new Console(this).install();
    new Events(this).install();
    new Clone(this).install();
    new Timers(this).install();
    new Hooks(this).install();
    new Streams(this).install();
    new Encoding(this).install();
    new Blobs(this).install();
    new Fetch(this).install();
    new Performances(this).install();
    new Process(this).install();
    new Errors(this).install();
    new Locales(this).install();
    new Temporals(this).install();
    new Syscalls(this).install();
  }
}
