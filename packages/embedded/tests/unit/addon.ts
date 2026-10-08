import { Module } from "node:module";

import { afterEach, describe, expect, test, vi } from "vitest";

interface Host {
  platform: NodeJS.Platform;
  arch: NodeJS.Architecture;
  target: string;
}

const PUBLISHED: readonly Host[] = [
  { platform: "darwin", arch: "arm64", target: "darwin-arm64" },
  { platform: "linux", arch: "arm64", target: "linux-arm64-gnu" },
  { platform: "linux", arch: "x64", target: "linux-x64-gnu" },
  { platform: "win32", arch: "x64", target: "win32-x64" },
];

async function load(
  platform: NodeJS.Platform,
  arch: NodeJS.Architecture,
): Promise<{ native: unknown; required: string[] }> {
  const required: string[] = [];
  const addon = { platform, arch };
  vi.spyOn(Module.prototype, "require").mockImplementation((specifier: string) => {
    required.push(specifier);
    return addon;
  });
  vi.spyOn(process, "platform", "get").mockReturnValue(platform);
  vi.spyOn(process, "arch", "get").mockReturnValue(arch);
  vi.resetModules();
  const { native } = await import("../../src/bun/addon");
  return { native, required };
}

describe("Bun addon loader", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  test.each(PUBLISHED)("loads the published $target addon on its host", async (host) => {
    const { native, required } = await load(host.platform, host.arch);

    expect(required).toEqual([`@estifanos-sh/convex-embedded-${host.target}/convex-embedded.node`]);
    expect(native).toEqual({ platform: host.platform, arch: host.arch });
  });

  test("names a host no release publishes an addon for", async () => {
    await expect(load("freebsd", "x64")).rejects.toThrow("freebsd-x64");
  });
});
