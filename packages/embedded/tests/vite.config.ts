import { defineConfig } from "vite-plus";

import { browserRuntimeLog } from "./browser/harness/log.js";
import { benchProject } from "./config/bench.js";
import { browserBenchProject, browserProject } from "./config/browser.js";
import { hostedBenchProject, hostedProject } from "./config/hosted.js";
import { webkitProject } from "./config/webkit.js";
import { causalProject, defaultProjects, demoProject, remoteProject } from "./config/projects.js";

export default defineConfig({
  plugins: [browserRuntimeLog()],
  test: {
    projects: [
      ...defaultProjects,
      benchProject,
      causalProject,
      remoteProject,
      hostedProject,
      hostedBenchProject,
      browserBenchProject,
      demoProject,
      browserProject,
      webkitProject,
    ],
  },
});
