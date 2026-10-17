// The diagnostics build's Babel transformer: Expo's, with TypeScript's `declare` fields allowed in
// the package's own sources, which the A/B harness (`../ab`) bundles as they are where the
// application bundles the built package. React Native's preset leaves `allowDeclareFields` off.
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const expo = require.resolve("expo");
const upstream: {
  transform(args: { filename: string; plugins?: unknown[] }): unknown;
  getCacheKey?(): string;
} = require(require.resolve("@expo/metro-config/babel-transformer", { paths: [expo] }));
const typescript = require.resolve("@babel/plugin-transform-typescript", {
  paths: [require.resolve("babel-preset-expo", { paths: [expo] })],
});
const SOURCES = /\/packages\/embedded\/src\/.*\.ts$/;

export function transform(args: { filename: string; plugins?: unknown[] }): unknown {
  if (!SOURCES.test(args.filename)) return upstream.transform(args);
  return upstream.transform({
    ...args,
    plugins: [...(args.plugins ?? []), [typescript, { allowDeclareFields: true }]],
  });
}

export function getCacheKey(): string {
  return `${upstream.getCacheKey?.() ?? ""}:declare-fields`;
}
