import { defineConfig } from "vite-plus";

import { browserRuntimeLog } from "./browser/harness/log.js";
import { benchProject } from "./config/bench.js";
import { browserProject } from "./config/browser.js";
import { webkitProject } from "./config/webkit.js";
import {
  causalProject,
  defaultProjects,
  demoProject,
  remoteProject,
  soakProject,
} from "./config/projects.js";

export default defineConfig({
  plugins: [browserRuntimeLog()],
  test: {
    projects: [
      ...defaultProjects,
      benchProject,
      causalProject,
      remoteProject,
      demoProject,
      soakProject,
      browserProject,
      webkitProject,
    ],
  },
});
