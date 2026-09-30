import { defineConfig } from "vite-plus";

import { benchProject } from "./config/bench.js";
import { browserProject } from "./config/browser.js";
import { webkitProject } from "./config/webkit.js";
import { pagedFieldBrowserProject, pagedFieldWebkitProject } from "./config/paged-field.js";
import { linearProjects } from "./config/linear.js";
import { pagedProjects } from "./config/paged.js";
import {
  causalProject,
  costProject,
  defaultProjects,
  demoProject,
  gauntletProject,
  remoteProject,
  soakProject,
  walFenceProject,
} from "./config/projects.js";

export default defineConfig({
  test: {
    // Vitest resolves the shuffle seed from the root config alone and shares it across projects.
    sequence: { seed: 20260829 },
    projects: [
      ...defaultProjects,
      benchProject,
      causalProject,
      costProject,
      walFenceProject,
      remoteProject,
      demoProject,
      gauntletProject,
      soakProject,
      browserProject,
      webkitProject,
      pagedFieldBrowserProject,
      pagedFieldWebkitProject,
      ...pagedProjects,
      ...linearProjects,
    ],
  },
});
