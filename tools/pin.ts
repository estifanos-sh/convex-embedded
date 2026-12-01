#!/usr/bin/env node
// A rustc wrapper for the profile-guided native builds (`tools/build.ts`): it replaces cargo's
// `-C metadata` with a hash of the crate's name, version and features. LLVM matches a profile to
// a function by its mangled name, which carries the crate's stable id, and cargo's metadata also
// hashes the target, so without this a profile trained for the host names none of an iOS or
// Android library's functions.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";

const [rustc = "rustc", ...args] = process.argv.slice(2);
const name = args[args.indexOf("--crate-name") + 1];
const features = args
  .filter((arg, at) => args[at - 1] === "--cfg" && arg.startsWith("feature="))
  .sort();
const pin = createHash("sha256")
  .update([name, process.env.CARGO_PKG_VERSION ?? "", ...features].join("\0"))
  .digest("hex")
  .slice(0, 16);
const pinned =
  name === undefined
    ? args
    : args.map((arg, at) =>
        args[at - 1] === "-C" && arg.startsWith("metadata=") ? `metadata=${pin}` : arg,
      );
const result = spawnSync(rustc, pinned, { stdio: "inherit" });
process.exit(result.status ?? 1);
