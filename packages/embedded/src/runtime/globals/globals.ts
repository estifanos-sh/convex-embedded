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
import { Codec } from "./text";
import { Timers } from "./timers";
import { Urls } from "./url";
import { Weak } from "./weak";
import type { Defined } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Defined} */
export class Globals {
  constructor(
    readonly engine: Engine,
    readonly port: Port,
  ) {}

  install(): void {
    const global = globalThis;
    // docs/spec/runtime/shim.yaml, Defined
    Reflect.deleteProperty(global, "queueMicrotask");
    Object.defineProperty(global, "self", {
      value: global,
      writable: true,
      enumerable: true,
      configurable: true,
    });
    // docs/spec/runtime/shim.yaml, Defined
    new Weak(this).install();
    new Urls(this).install();
    new Cryptography(this).install();
    new Console(this).install();
    new Events(this).install();
    new Clone(this).install();
    new Timers(this).install();
    new Hooks(this).install();
    new Streams(this).install();
    new Codec(this).install();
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
