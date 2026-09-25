import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Codec, type HostOperations, type Operations, type Types } from "../../src/storage/call";
import { DRAW, HOST, OPERATIONS } from "../testkit/binding";
import { settings } from "../testkit/merge/history";
import { nativeModule } from "../testkit/native";

/**
 * The two generated codecs agree byte for byte: a value TypeScript encodes, Rust decodes and
 * encodes again to the same bytes, and TypeScript reads those back to the value it drew; so for
 * every declared type and call, each side decodes what the other encodes.
 */

type Echo = (name: string, bytes: Uint8Array) => Uint8Array | null;

function echo(): Echo {
  const found: unknown = Reflect.get(nativeModule(), "testkitBindingEcho");
  if (typeof found !== "function") throw new Error("build the native artifact with testkit");
  return (name, bytes) => {
    const echoed: unknown = Reflect.apply(found, undefined, [name, bytes]);
    if (echoed !== null && !(echoed instanceof Uint8Array))
      throw new Error("the echo answers bytes");
    return echoed;
  };
}

const NAMES = Object.keys(DRAW) as (keyof Types)[];
const PATHS = Object.keys(OPERATIONS) as (keyof Operations)[];
const HOSTS = Object.keys(HOST) as (keyof HostOperations)[];

test("Rust reads every value TypeScript encodes and encodes it to the same bytes", () => {
  const rust = echo();
  hegel.test((tc) => {
    const name = tc.draw(gs.sampledFrom(NAMES));
    const value = DRAW[name](tc);
    const bytes = Codec.encode(name, value as never);
    const echoed = rust(name, bytes);
    expect(echoed).toEqual(bytes);
    expect(Codec.decode(name, bytes)).toEqual(value);
  }, settings(300));
});

test("Rust reads every call and host call TypeScript encodes, to the same bytes", () => {
  const rust = echo();
  hegel.test((tc) => {
    if (tc.draw(gs.booleans())) {
      const path = tc.draw(gs.sampledFrom(PATHS));
      const bytes = Codec.call(path, OPERATIONS[path](tc) as never);
      expect(rust("StoreCall", bytes) ?? rust("RemoteCall", bytes)).toEqual(bytes);
    } else {
      const path = tc.draw(gs.sampledFrom(HOSTS));
      const bytes = Codec.host(path, HOST[path](tc) as never);
      expect(rust("HostCall", bytes)).toEqual(bytes);
    }
  }, settings(300));
});
