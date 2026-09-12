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
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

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
  test("uses exact paths for constrained generated and native artifacts", () => {
    const packageRoot = fileURLToPath(new URL("../..", import.meta.url));
    const manifest = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as {
      files: string[];
    };
    const constrained = [
      "dist/bun",
      "dist/component",
      "dist/devtools",
      "dist/expo",
      "dist/internal",
      "dist/thread",
      "dist/wasm",
      "native",
      "android",
      "ios",
    ];
    expect(
      manifest.files.filter((path) =>
        constrained.some(
          (directory) =>
            path === directory || (path.startsWith(`${directory}/`) && /[*!?[{]/.test(path)),
        ),
      ),
    ).toEqual([]);
  });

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

const root = join(dirname(fileURLToPath(import.meta.url)), "../../../..");

function jobBody(workflow: string, name: string) {
  const header = `  ${name}:\n`;
  const start = workflow.indexOf(header);
  expect(start, `missing ${name} job`).toBeGreaterThanOrEqual(0);

  const remaining = workflow.slice(start + header.length);
  const next = remaining.search(/\n  [a-z][a-z-]*:\n/);
  return next === -1 ? remaining : remaining.slice(0, next);
}

describe("Embedded publishing workflow", () => {
  test("packs TypeScript before the standalone WASM artifact", () => {
    const manifest = JSON.parse(
      readFileSync(join(root, "packages/embedded/package.json"), "utf8"),
    ) as {
      scripts: Record<string, string>;
    };
    const wasm = manifest.scripts.wasm;
    expect(wasm.indexOf("vp pack")).toBeGreaterThanOrEqual(0);
    expect(wasm.indexOf("node scripts/wasm.ts")).toBeGreaterThan(wasm.indexOf("vp pack"));
  });

  test("builds WASM before a surface check reads its packaged metadata", () => {
    const workflows = ["preview.yml", "publish.yml"];

    for (const name of workflows) {
      const workflow = readFileSync(join(root, ".github/workflows", name), "utf8");
      const wasm = workflow.indexOf("@estifanos-sh/convex-embedded#wasm");
      const surface = workflow.indexOf("@estifanos-sh/convex-embedded#test:surface");
      expect(wasm, `${name} must build the browser artifact`).toBeGreaterThanOrEqual(0);
      expect(surface, `${name} must run the surface check`).toBeGreaterThanOrEqual(0);
      expect(wasm, `${name} must build WASM before the surface check`).toBeLessThan(surface);
    }
  });

  test("uses the approved runner matrix and isolates the trusted publish boundary", () => {
    const workflowPaths = [
      ".github/workflows/benchmark.yml",
      ".github/workflows/preview.yml",
      ".github/workflows/publish.yml",
      ".github/workflows/release-native.yml",
    ];
    const workflows = workflowPaths.map((path) => readFileSync(join(root, path), "utf8"));
    const labels = readFileSync(join(root, ".github/actionlint.yaml"), "utf8");
    const declared = [
      "blacksmith-2vcpu-ubuntu-2404",
      "blacksmith-8vcpu-ubuntu-2404",
      "blacksmith-16vcpu-ubuntu-2404",
      "blacksmith-8vcpu-ubuntu-2404-arm",
      "blacksmith-6vcpu-macos-15",
      "blacksmith-8vcpu-windows-2025",
    ];

    for (const runner of declared) expect(labels).toContain(runner);
    for (const [index, workflow] of workflows.entries()) {
      expect(workflow).not.toContain("depot");
      for (const [, runner] of workflow.matchAll(/^\s*runs-on:\s+([^\s#]+).*$/gm)) {
        if (runner === "${{") continue;
        const isTrustedPublish =
          workflowPaths[index] === ".github/workflows/publish.yml" && runner === "ubuntu-24.04";
        const isPathFilter =
          workflowPaths[index] === ".github/workflows/preview.yml" && runner === "ubuntu-24.04";
        expect(isTrustedPublish || isPathFilter || declared.includes(runner)).toBe(true);
      }
      for (const [, runner] of workflow.matchAll(/^\s*- runner:\s+([^\s#]+).*$/gm)) {
        expect(declared).toContain(runner);
      }
    }

    const publish = workflows[workflowPaths.indexOf(".github/workflows/publish.yml")!];
    const preview = workflows[workflowPaths.indexOf(".github/workflows/preview.yml")!];
    expect(jobBody(preview, "changes")).toContain("runs-on: ubuntu-24.04");
    const publishJob = jobBody(publish, "publish");
    expect(publishJob).toContain("runs-on: ubuntu-24.04");
    expect(publishJob).toContain("id-token: write");
    expect(publishJob).toContain("actions/setup-node@249970729cb0ef3589644e2896645e5dc5ba9c38");
    expect(publishJob).toContain(
      "actions/download-artifact@3e5f45b2cfb9172054b4087a40e8e0b5a5461e7c",
    );
    expect(publishJob).toContain(
      "softprops/action-gh-release@c12583777ecdfd3be55c69cf75464299dc01057e",
    );
    expect(publish.match(/^\s*runs-on:\s+ubuntu-24\.04\s*$/gm) ?? []).toHaveLength(1);
  });

  test("assembles every runtime before publishing the independently verified package", () => {
    const workflow = readFileSync(join(root, ".github/workflows/publish.yml"), "utf8");

    for (const target of ["darwin-arm64", "linux-arm64-gnu", "linux-x64-gnu", "win32-x64"]) {
      expect(workflow).toContain(`target: ${target}`);
    }
    expect(workflow).not.toContain("target: darwin-x64");
    expect(workflow).toContain("Build every Apple slice through the Expo hook");
    expect(workflow).toContain("Build every Android ABI through the Expo hook");
    expect(workflow).not.toContain("depot");
    expect(workflow).toContain("blacksmith-16vcpu-ubuntu-2404");
    expect(workflow).toContain("needs: [gate, javascript]");
    expect(workflow).toContain("Download JavaScript bundle for the Node smoke test");
    expect(workflow).toContain("Enable pnpm for the Expo compile fixture");
    expect(workflow).toContain("node packages/embedded/scripts/publish.ts pack");
    expect(workflow).toContain("node packages/embedded/scripts/publish.ts prepare-build");
    expect(workflow).toContain("node packages/embedded/scripts/publish.ts qualify-tarball");
    expect(workflow).toMatch(
      /name: Prepare and pack the verified Embedded package[\s\S]*?name: Qualify exact packed artifact[\s\S]*?qualify-tarball artifacts\/convex-embedded\.tgz/,
    );
    expect(workflow).toContain(
      "npm's directory publish payload differs from the qualified archive",
    );
    expect(workflow).toContain("npm publish ./publish/package");
    expect(workflow).not.toContain("npm publish ./artifacts/convex-embedded.tgz");
    expect(workflow).toContain("verify-published-readme");
    expect(workflow).toContain("npm did not store the assembled package README");
    expect(workflow).not.toContain("NPM_BOOTSTRAP_TOKEN");
    expect(workflow).toContain('NPM_CONFIG_PROVENANCE: "true"');
    expect(workflow).toContain("Publish package preview prerelease");
    expect(workflow).toContain("gh release create");
    expect(workflow).toContain("artifacts/convex-embedded.tgz");
    expect(workflow).toContain("tar -xOzf artifacts/convex-embedded.tgz package/package.json");
    expect(workflow).not.toContain("pkg-pr-new");
    expect(workflow).toContain("Prerelease and release modes require a v* tag");
    expect(workflow).toContain("options: [verify, preview, prerelease, release]");
    expect(workflow).toContain("dist_tag=latest");
    expect(workflow).not.toContain("dist_tag=preview");
    expect(workflow).toContain("CONVEX_EMBEDDED_PUBLISH_VERSION");
    expect(workflow).toContain("@estifanos-sh/convex-embedded");
    expect(workflow).not.toContain("get-convex/embedded");
    expect(workflow).not.toContain("github.repository ==");
    expect(workflow).toContain("Refusing to publish unexpected package");
    expect(workflow).toContain("Verify packaged Linux Node durability");
    expect(workflow).toContain(
      "Verify production WASM OPFS conformance, recovery, stress, and memory ceilings",
    );
    expect(workflow).toContain("tests/browser/runtime.ts -t");
    expect(workflow).toContain("candidate_cold_and_warm_stress_preserves_every_row");
    expect(workflow).toContain("result_only_cursor_updates_batch_projection_dependencies");
    expect(workflow).toContain("cargo test -p storage --features testkit --test migration");
    expect(workflow).toContain("cargo test -p mobile");
    expect(workflow).toContain("vp test run packages/embedded/tests/unit/expo.ts");
    expect(workflow).not.toContain('tags: ["v*"]');
    expect(workflow).not.toContain('[[ "$EVENT" == "push" ]]');
    expect(workflow).not.toContain("pull_request_target:");
    expect(workflow).not.toContain("labels.*.name, 'npm package'");
    expect(workflow).toContain('PACKAGE_PREVIEW" == "true"');
    expect(workflow).toContain('INPUT_MODE" == "prerelease"');
    expect(workflow).toContain(
      'npm dist-tag add "${{ steps.release.outputs.package }}@${{ steps.release.outputs.version }}" preview',
    );
    expect(workflow).toContain("blacksmith-8vcpu-ubuntu-2404-arm");
    expect(workflow).toContain("This job is deliberately credential-free");
    expect(workflow).toContain("Package releases must dispatch the reviewed workflow from main.");
    expect(workflow).toContain("Download exact JavaScript and WASM artifact");
    expect(workflow).not.toContain("Build production Node and WASM artifacts");
    expect(workflow).toMatch(
      /name: Checkout exact source[\s\S]*?fetch-depth: 0[\s\S]*?name: Verify storage migrations/,
    );
    expect(workflow).toMatch(/name: Assemble[\s\S]*?name: Checkout[\s\S]*?fetch-depth: 0/);
    expect(workflow).toContain("name: Qualify");
    expect(workflow).toContain("Bind packed artifact digest");
    expect(workflow).toContain("tarball_sha256: ${{ steps.tarball.outputs.sha256 }}");
    expect(workflow).toContain(
      "ASSEMBLED_TARBALL_SHA256: ${{ needs.assemble.outputs.tarball_sha256 }}",
    );
    expect(workflow).toContain("Embedded package SHA-256: $ASSEMBLED_TARBALL_SHA256");
    expect(workflow).toContain(
      "EXPECTED_TARBALL_SHA256: ${{ needs.release-tag.outputs.tarball_sha256 }}",
    );
    expect(workflow).toContain("Downloaded package digest $ACTUAL_TARBALL_SHA256");
    expect(workflow).toContain("needs: [gate, qualification, javascript, node, apple, android]");
    expect(workflow).toContain("name: Tag");
    expect(workflow).not.toContain("git fetch --no-tags origin main");
    expect(workflow).toContain('git merge-base --is-ancestor "$SOURCE_SHA" origin/main');
    expect(workflow).toContain("ref: ${{ needs.gate.outputs.sha }}");
    expect(workflow).toContain("EXPECTED_SHA: ${{ needs.gate.outputs.sha }}");
    expect(workflow).toContain("ASSEMBLED_SHA: ${{ needs.assemble.outputs.sha }}");
    expect(workflow).toContain("needs: [gate, qualification, assemble, release-tag]");
    expect(workflow).toContain("RELEASE_TAG: ${{ needs.release-tag.outputs.tag }}");
    expect(workflow).not.toContain("Tag merged release and start the trusted build");
  });

  test("ordinary CI retains complete package coverage", () => {
    const workflow = readFileSync(join(root, ".github/workflows/preview.yml"), "utf8");
    const native = readFileSync(join(root, ".github/workflows/release-native.yml"), "utf8");
    const rust = readFileSync(join(root, ".github/actions/rust/action.yml"), "utf8");
    const manifest = JSON.parse(readFileSync(join(root, "package.json"), "utf8")) as {
      scripts: Record<string, string>;
    };
    const expo = JSON.parse(readFileSync(join(root, "demos/expo/package.json"), "utf8")) as {
      scripts: Record<string, string>;
    };
    const engine = readFileSync(join(root, "demos/expo/tests/engine.ts"), "utf8");

    expect(manifest.scripts.rust).toBe("cargo test --workspace --all-features --locked");
    expect(expo.scripts.test).toContain("@estifanos-sh/convex-embedded#native");
    expect(engine).not.toContain("context.skip");
    expect(jobBody(workflow, "browser")).not.toContain("continue-on-error");
    expect(workflow).not.toContain("pkg-pr-new publish");
    expect(workflow).not.toContain("Publish preview");
    expect(workflow).not.toContain("large-runner");
    expect(workflow).not.toContain("depot");
    expect(workflow).toContain("blacksmith-8vcpu-ubuntu-2404");
    expect(workflow).toContain("blacksmith-16vcpu-ubuntu-2404");
    expect(workflow).toContain("blacksmith-6vcpu-macos-15");
    expect(native).not.toContain("large-runner");
    expect(native).not.toContain("depot");
    expect(native).not.toContain('tags: ["v*"]');
    expect(native).not.toContain("schedule:");
    expect(native).toContain("workflow_dispatch:");
    expect(native).toContain("blacksmith-16vcpu-ubuntu-2404");
    expect(native).toContain("blacksmith-6vcpu-macos-15");
    expect(workflow).not.toContain("- '.github/workflows/**'");
    for (const name of ["mobile-apple", "mobile-android"]) {
      const job = jobBody(workflow, name);

      expect(job).toContain("needs.changes.outputs.mobile == 'true'");
      expect(job).toContain("github.event.pull_request.labels.*.name, 'native'");
      expect(job).toContain("github.event_name != 'pull_request'");
    }
    for (const name of ["verify", "wasm"]) {
      const job = jobBody(workflow, name);

      expect(job).toContain("uses: voidzero-dev/setup-vp@v1");
      expect(job).toContain("node-version: 24.18.0");
      expect(job).toContain("cache: true");
      expect(job).toContain("args: ['--frozen-lockfile']");
      expect(job).not.toContain("actions/setup-node@v6");
      expect(job).not.toContain("corepack enable");
      expect(job).not.toContain("pnpm install --frozen-lockfile");
      expect(job).not.toContain("node_modules/.bin");
    }
    expect(rust).toContain("toolchain: nightly-2026-06-09");
    expect(rust).toContain("wasm32-wasip1-threads");
  });
});
