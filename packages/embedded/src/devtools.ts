/// <reference lib="dom" />

import { TanStackDevtoolsCore } from "@tanstack/devtools";
import type { EmbeddedClient } from "./runtime/client";
import { createEmbeddedDevtoolsSource } from "./devtools/core/source";
import { createEmbeddedDevtoolsPanel } from "./devtools/mount";
import type { MountEmbeddedDevtoolsOptions, MountedEmbeddedDevtools } from "./devtools/types";

export type { MountEmbeddedDevtoolsOptions, MountedEmbeddedDevtools } from "./devtools/types";

/**
 * Mounts the browser-only embedded devtools panel for an open client.
 *
 * @param client The open client whose trace and connection state the panel shows.
 * @param options Panel placement.
 * @returns A handle that removes the panel and its subscriptions.
 * @throws When called outside a DOM-capable browser environment.
 */
export function mountEmbeddedDevtools(
  client: EmbeddedClient,
  options: MountEmbeddedDevtoolsOptions = {},
): MountedEmbeddedDevtools {
  const panel = createEmbeddedDevtoolsPanel({
    createSource: () => createEmbeddedDevtoolsSource(client),
    loadApp: async () => {
      const { mountEmbeddedDevtoolsApp } = await import("./devtools/ui/app");
      return mountEmbeddedDevtoolsApp;
    },
  });
  const target = options.target ?? document.body;
  const host = document.createElement("div");
  target.append(host);

  const devtools = new TanStackDevtoolsCore({
    config: {
      defaultOpen: options.defaultOpen ?? false,
      position: options.position ?? "bottom-right",
    },
    plugins: [panel.plugin],
  });
  devtools.mount(host);
  let unmounted = false;
  return {
    unmount() {
      if (unmounted) return;
      unmounted = true;
      let firstError: unknown;
      let hasError = false;
      try {
        panel.dispose();
      } catch (error) {
        firstError = error;
        hasError = true;
      }
      try {
        devtools.unmount();
      } catch (error) {
        if (!(error instanceof Error) || error.message !== "Devtools is not mounted") {
          if (!hasError) {
            firstError = error;
            hasError = true;
          }
        }
      }
      try {
        host.remove();
      } catch (error) {
        if (!hasError) {
          firstError = error;
          hasError = true;
        }
      }
      if (hasError) throw firstError;
    },
  };
}
