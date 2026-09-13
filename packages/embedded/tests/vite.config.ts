import { defineConfig } from "vite-plus";

import { browserRuntimeLog } from "./browser/harness/log.js";
import { browserBenchProject } from "./bench/config/browser.js";
import { hostedBenchProject } from "./bench/config/hosted.js";
import { benchProject } from "./config/bench.js";
import { browserProject } from "./config/browser.js";
import { replicationProject } from "./config/replication.js";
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
      replicationProject,
      hostedBenchProject,
      browserBenchProject,
      demoProject,
      browserProject,
      webkitProject,
    ],
  },
});
