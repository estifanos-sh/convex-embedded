/**
 * @packageDocumentation
 */
export * from "./bundler/vite";
// `export *` omits the default binding, and this entrypoint has one.
export { default } from "./bundler/vite";
