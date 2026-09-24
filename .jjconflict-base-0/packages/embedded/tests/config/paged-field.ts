import type { TestProjectInlineConfiguration } from "vitest/config";

import { browserProject } from "./browser.js";
import { webkitProject } from "./webkit.js";

export const pagedFieldBrowserProject = {
  ...browserProject,
  test: {
    ...browserProject.test,
    include: ["tests/browser/paged-field.ts"],
    name: "paged-field-browser",
    testTimeout: 900_000,
  },
} satisfies TestProjectInlineConfiguration;

export const pagedFieldWebkitProject = {
  ...webkitProject,
  test: {
    ...webkitProject.test,
    include: ["tests/browser/paged-field.ts"],
    name: "paged-field-webkit",
    testTimeout: 900_000,
  },
} satisfies TestProjectInlineConfiguration;
