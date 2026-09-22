import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, describe, expect, test, vi } from "vitest";

import {
  preparePackage,
  prepareBuildVersion,
  qualifyTarball,
  packPackage,
  packageName,
  packageRepository,
  requiredPackageFiles,
  verifyManifest,
  verifyPublishedReadme,
  verifyReadme,
  verifyPackageTree,
  verifyPackedFiles,
} from "../../scripts/publish.js";

const temporary: string[] = [];

function packageReadme(): string {
  return [
    "# Embedded",
    `\`${packageName}\``,
    "## Install",
    "## Configure Convex",
    "## Define data",
    "## Configure Vite",
    "## Create a browser client",
  ].join("\n");
}

afterEach(() => {
  vi.unstubAllEnvs();
  for (const path of temporary.splice(0)) rmSync(path, { force: true, recursive: true });
});

describe("Embedded package publication", () => {
  test("requires self-contained npm documentation", () => {
    expect(() => verifyReadme("# Embedded\n## Configure Convex\n")).toThrow(
      "README is missing required section",
    );
    expect(() =>
      verifyReadme(
        [
          "# Embedded",
          `\`${packageName}\``,
          "## Install",
          "## Configure Convex",
          "## Define data",
          "## Configure Vite",
          "## Create a browser client",
        ].join("\n"),
      ),
    ).not.toThrow();
  });

  test("requires npm's package-page README to match the exact qualified directory", () => {
    const directory = mkdtempSync(join(tmpdir(), "convex-embedded-npm-readme-"));
    temporary.push(directory);
    const readme = packageReadme();
    writeFileSync(join(directory, "README.md"), readme);

    expect(() =>
      verifyPublishedReadme(directory, `${packageName}@0.0.1`, () => readme),
    ).not.toThrow();
    expect(() =>
      verifyPublishedReadme(directory, `${packageName}@0.0.1`, () => `${readme}\nchanged`),
    ).toThrow("does not match the assembled package");
  });

  test("preserves the package identity and strips lifecycle builds", () => {
    const directory = mkdtempSync(join(tmpdir(), "convex-embedded-publish-"));
    temporary.push(directory);
    writeFileSync(
      join(directory, "package.json"),
      JSON.stringify({
        name: packageName,
        publishConfig: { access: "restricted" },
        scripts: { build: "vp pack", postinstall: "false", prepack: "false" },
        dependencies: { unplugin: "catalog:" },
        optionalDependencies: { "solid-js": "catalog:" },
        version: "0.0.1",
      }),
    );

    preparePackage(directory);

    const manifest = JSON.parse(readFileSync(join(directory, "package.json"), "utf8")) as {
      name: string;
      publishConfig: { access: string };
      repository: { url: string };
      scripts: Record<string, string>;
      dependencies: Record<string, string>;
      optionalDependencies: Record<string, string>;
    };
    expect(manifest.name).toBe(packageName);
    expect(manifest.repository.url).toContain(packageRepository);
    expect(manifest.publishConfig.access).toBe("public");
    expect(manifest.scripts).toEqual({ build: "vp pack" });
    expect(manifest.dependencies.unplugin).toBe("^2.3.10");
    expect(manifest.optionalDependencies["solid-js"]).toBe("^1.9.13");
  });

  test("stamps the release version before build without changing package identity", () => {
    const directory = mkdtempSync(join(tmpdir(), "convex-embedded-build-version-"));
    temporary.push(directory);
    writeFileSync(
      join(directory, "package.json"),
      JSON.stringify({ name: packageName, version: "0.0.1" }),
    );

    prepareBuildVersion(directory, "0.0.1-preview-3");

    expect(JSON.parse(readFileSync(join(directory, "package.json"), "utf8"))).toMatchObject({
      name: packageName,
      version: "0.0.1-preview-3",
    });
    expect(() => prepareBuildVersion(directory, "not-a-version")).toThrow("must be semver");
  });

  test("rejects a package identity other than the independent release package", () => {
    expect(() =>
      verifyManifest(
        {
          name: "@convex-dev/embedded",
          repository: { type: "git", url: `git+${packageRepository}.git` },
          version: "0.0.1",
        },
        "release",
      ),
    ).toThrow(`only ${packageName} is allowed`);
  });

  test("requires every runtime artifact in the packed payload", () => {
    const complete = new Set(requiredPackageFiles().map((path) => `package/${path}`));
    expect(() => verifyPackedFiles(complete)).not.toThrow();
    complete.delete("package/native/android/x86_64/libconvex_embedded_mobile.so");
    expect(() => verifyPackedFiles(complete)).toThrow("x86_64");

    for (const path of [
      "package/LICENSE",
      "package/README.md",
      "package/dist/artifact.json",
      "package/dist/browser-embedded.mjs",
      "package/dist/thread/browser-worker.mjs",
    ]) {
      const withMissingArtifact = new Set(
        requiredPackageFiles().map((entry) => `package/${entry}`),
      );
      withMissingArtifact.delete(path);
      expect(() => verifyPackedFiles(withMissingArtifact)).toThrow(path.replace("package/", ""));
    }
  });

  test("packs and re-verifies the exact prepared payload", () => {
    vi.stubEnv("npm_config_offline", "true");
    const directory = mkdtempSync(join(tmpdir(), "convex-embedded-package-"));
    const destination = mkdtempSync(join(tmpdir(), "convex-embedded-tarball-"));
    const consumer = mkdtempSync(join(tmpdir(), "convex-embedded-consumer-"));
    temporary.push(directory, destination, consumer);
    vi.stubEnv("npm_config_cache", join(consumer, ".npm-cache"));
    writeFileSync(
      join(directory, "package.json"),
      JSON.stringify({
        exports: { "./node": "./dist/node.mjs" },
        files: [
          "ConvexEmbeddedNative.podspec",
          "android",
          "dist",
          "expo-module.config.json",
          "ios",
          "native",
        ],
        name: packageName,
        scripts: { prepack: "false" },
        version: "0.0.0",
      }),
    );
    for (const path of requiredPackageFiles()) {
      const absolute = join(directory, path);
      mkdirSync(join(absolute, ".."), { recursive: true });
      writeFileSync(
        absolute,
        path === "dist/artifact.json"
          ? JSON.stringify({ packageVersion: "0.0.0" })
          : path === "README.md"
            ? packageReadme()
            : path === "dist/node.mjs"
              ? "export {};\n"
              : "fixture",
      );
    }

    preparePackage(directory);
    const tarball = packPackage(directory, destination, "preview");
    expect(() => qualifyTarball(tarball, "preview")).not.toThrow();

    const unpacked = join(destination, "unpacked");
    const repacked = join(destination, "repacked");
    mkdirSync(unpacked);
    mkdirSync(repacked);
    execFileSync("tar", ["-xzf", tarball, "-C", unpacked]);
    execFileSync("npm", ["pack", "--ignore-scripts", "--pack-destination", repacked], {
      cwd: join(unpacked, "package"),
      stdio: "pipe",
    });
    const repackedTarball = join(
      repacked,
      readdirSync(repacked).find((name) => name.endsWith(".tgz"))!,
    );
    expect(readFileSync(repackedTarball)).toEqual(readFileSync(tarball));

    expect(readFileSync(tarball).byteLength).toBeGreaterThan(0);
    writeFileSync(
      join(consumer, "package.json"),
      JSON.stringify({ name: "consumer", private: true }),
    );
    execFileSync(
      "pnpm",
      [
        "add",
        "--offline",
        "--store-dir",
        join(consumer, ".pnpm-store"),
        `${packageName}@file:${tarball}`,
      ],
      {
        cwd: consumer,
        stdio: "pipe",
      },
    );
    const aliased = join(consumer, "node_modules/@estifanos-sh/convex-embedded/package.json");
    expect(existsSync(aliased)).toBe(true);
    expect(JSON.parse(readFileSync(aliased, "utf8")).name).toBe(packageName);
  }, 20_000);

  test("requires release metadata, documentation, and runtime artifacts to agree", () => {
    const directory = mkdtempSync(join(tmpdir(), "convex-embedded-artifact-version-"));
    temporary.push(directory);
    writeFileSync(
      join(directory, "package.json"),
      JSON.stringify({
        name: packageName,
        version: "0.0.1-preview-3",
      }),
    );
    for (const path of requiredPackageFiles()) {
      const absolute = join(directory, path);
      mkdirSync(join(absolute, ".."), { recursive: true });
      writeFileSync(
        absolute,
        path === "dist/artifact.json"
          ? JSON.stringify({ packageVersion: "wrong" })
          : path === "README.md"
            ? packageReadme()
            : "fixture",
      );
    }
    preparePackage(directory, "0.0.1-preview-3");

    expect(() => verifyPackageTree(directory, "prerelease")).toThrow(
      "artifact version does not match",
    );
  });

  test("rejects placeholder and prerelease versions", () => {
    const manifest = {
      name: packageName,
      repository: { type: "git", url: `git+${packageRepository}.git` },
    };
    expect(() => verifyManifest({ ...manifest, version: "0.0.0" }, "release")).toThrow(
      "nonzero stable",
    );
    expect(() => verifyManifest({ ...manifest, version: "0.1.0-beta.1" }, "release")).toThrow(
      "nonzero stable",
    );
    expect(() =>
      verifyManifest({ ...manifest, version: "0.0.1-preview-0" }, "prerelease"),
    ).not.toThrow();
    expect(() => verifyManifest({ ...manifest, version: "0.0.1" }, "prerelease")).toThrow(
      "x.y.z-prerelease",
    );
    expect(() => verifyManifest({ ...manifest, version: "0.0.0" }, "preview")).not.toThrow();
  });

  test("assigns a prerelease version in the assembled package tree", () => {
    const directory = mkdtempSync(join(tmpdir(), "convex-embedded-prerelease-"));
    temporary.push(directory);
    writeFileSync(
      join(directory, "package.json"),
      JSON.stringify({ name: packageName, version: "0.0.0" }),
    );

    preparePackage(directory, "0.0.1-preview-0");

    const manifest = JSON.parse(readFileSync(join(directory, "package.json"), "utf8")) as {
      name: string;
      version: string;
    };
    expect(manifest).toMatchObject({ name: packageName, version: "0.0.1-preview-0" });
  });
});
