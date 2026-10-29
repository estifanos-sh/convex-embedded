// The external source trees the build compiles, each fetched once by its release's digest into
// `target/sources/<name>-<version>` (`CONVEX_EMBEDDED_SOURCES` moves the directory), the verified
// archive kept beside it by digest so only an absent archive touches the network; the crates'
// build scripts only read from there. It imports nothing outside Node: an EAS builder runs it
// before install.
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

type Source = {
  name: string;
  version: string;
  /** `{platform}` is `<arm64|x86_64>-<macos|linux>`. */
  url: string;
  /** One digest, or one per platform. */
  sha256: string | Record<string, string>;
  /** Leading path components the archive wraps its files in. */
  strip: number;
  /** The archive paths to extract, as the archive names them; all when absent. */
  keep?: string[];
  /** Patches under the repository, applied in order with `-p1` to the extracted tree. */
  patches: string[];
};

export const SOURCES: Source[] = [
  {
    // clang, wasi-libc and libc++, which QuickJS and ICU4C compile against for WebAssembly.
    name: "wasi-sdk",
    version: "34",
    url: "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sdk-34.0-{platform}.tar.gz",
    sha256: {
      "arm64-macos": "9c59398106b417f8f14913380fdf0097a8cc0ff4af9eb3ce0065a859e88d49e9",
      "x86_64-macos": "87d27fa8adc68dee59bfbf2e22a6d34ef717c34d6bf1d8af2a56fc929d9ce0eb",
      "arm64-linux": "f7e243dff54d60bcc576e94d6166b69f410f2500ae4a9ceef34315be10e77971",
      "x86_64-linux": "b761e3a0721dbae9c09a0059e5fdb2bf917d1b4a8a7b430fb3b5aafb0984b2c4",
    },
    strip: 1,
    patches: [],
  },
  {
    name: "icu4c",
    version: "77.1",
    url: "https://github.com/unicode-org/icu/releases/download/release-77-1/icu4c-77_1-src.tgz",
    sha256: "588e431f77327c39031ffbb8843c0e3bc122c211374485fa87dc5f3faff24061",
    strip: 1,
    keep: ["icu/source/common", "icu/source/i18n", "icu/source/stubdata"],
    patches: ["crates/icu/icu4c/convex-embedded.patch"],
  },
  {
    name: "quickjs-ng",
    version: "0.17.0",
    url: "https://github.com/quickjs-ng/quickjs/releases/download/v0.17.0/quickjs-amalgam.zip",
    sha256: "a0955463c74809173a253ff87365095e6972e8b171cfb6aa8a1e781adf35cfeb",
    strip: 0,
    keep: ["quickjs-amalgam.c", "quickjs.h"],
    patches: [
      "crates/runtime/quickjs/convex-embedded.patch",
      "crates/runtime/quickjs/set-loc-check.patch",
      "crates/runtime/quickjs/array-slice-splice.patch",
      "crates/runtime/quickjs/specialise.patch",
      "crates/runtime/quickjs/prototype-marks.patch",
      "crates/runtime/quickjs/json.patch",
    ],
  },
];

const ROOT = dirname(dirname(fileURLToPath(import.meta.url)));
const HOME = resolve(process.env.CONVEX_EMBEDDED_SOURCES ?? join(ROOT, "target/sources"));

/** What a source's fetch refuses with; `build.ts` reports it without a stack. */
export class Failure extends Error {}

const sha256 = (bytes: Buffer): string => createHash("sha256").update(bytes).digest("hex");

const sh = (command: string, args: string[], cwd: string): void => {
  const result = spawnSync(command, args, { cwd, stdio: "inherit" });
  if (result.status !== 0)
    throw new Failure(`${command} ${args.join(" ")} exited ${result.status}`);
};

const fetchSource = async (source: Source): Promise<string> => {
  const home = join(HOME, `${source.name}-${source.version}`);
  const platform = `${process.arch === "arm64" ? "arm64" : "x86_64"}-${process.platform === "darwin" ? "macos" : "linux"}`;
  const digest = typeof source.sha256 === "string" ? source.sha256 : source.sha256[platform];
  if (digest === undefined) throw new Failure(`no ${source.name} release for ${platform}`);
  const patches = source.patches.map((patch) => sha256(readFileSync(join(ROOT, patch))));
  const stamp = `${digest} ${patches.join(" ")}`;
  if (existsSync(join(home, ".stamp")) && readFileSync(join(home, ".stamp"), "utf8") === stamp)
    return home;
  const url = source.url.replace("{platform}", platform);
  const archive = join(HOME, `${digest}${url.endsWith(".zip") ? ".zip" : ".tar.gz"}`);
  // A kept archive is trusted only by its bytes: a truncated or damaged one is fetched again.
  if (existsSync(archive) && sha256(readFileSync(archive)) !== digest)
    rmSync(archive, { force: true });
  if (!existsSync(archive)) {
    console.log(`downloading ${url}`);
    const response = await fetch(url);
    if (!response.ok) throw new Failure(`${url}: ${response.status}`);
    const bytes = Buffer.from(await response.arrayBuffer());
    if (sha256(bytes) !== digest) throw new Failure(`${url}: digest differs from the release`);
    mkdirSync(HOME, { recursive: true });
    const partial = `${archive}.${process.pid}`;
    writeFileSync(partial, bytes);
    renameSync(partial, archive);
  }
  mkdirSync(HOME, { recursive: true });
  const stage = mkdtempSync(join(HOME, `.${source.name}-`));
  try {
    const tree = join(stage, "tree");
    mkdirSync(tree);
    if (archive.endsWith(".zip"))
      sh("unzip", ["-q", archive, ...(source.keep ?? []), "-d", tree], stage);
    else
      sh(
        "tar",
        ["-xzf", archive, "-C", tree, `--strip-components=${source.strip}`, ...(source.keep ?? [])],
        stage,
      );
    for (const patch of source.patches) sh("patch", ["-p1", "-s", "-i", join(ROOT, patch)], tree);
    writeFileSync(join(tree, ".stamp"), stamp);
    rmSync(home, { recursive: true, force: true });
    renameSync(tree, home);
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
  return home;
};

/** The directory of the source `name`, fetched where absent. */
export const source = async (name: string): Promise<string> =>
  fetchSource(SOURCES.find((each) => each.name === name) ?? fail(name));

const fail = (name: string): never => {
  throw new Failure(`no source ${name}`);
};
