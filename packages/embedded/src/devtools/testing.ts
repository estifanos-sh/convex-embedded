/**
 * Test-only entry: the panel's source, so a browser harness can read device tables and reset the
 * local store through the same bridge the panel uses. Spans come from `client.trace.subscribe`.
 */
export { DevtoolsSource } from "./core/source";
