/**
 * A spec file a comment cites (`import type { Rule } from ".../docs/spec/sync/pages.yaml"`),
 * as a project without the spec's content mapper sees it: the spec check (`tsconfig.spec.json`)
 * maps the file itself, and a rule it does not hold fails there.
 */
declare module "*.md";
declare module "*.yaml";
