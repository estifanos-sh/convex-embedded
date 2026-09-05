import { defineComponent } from "convex/server";

/**
 * The native CRDT kernel, isolated from the `embedded` component as
 * `law:crdt-native-schema-v1` requires. It reuses four table names — `mutations`, `replays`,
 * `crdtFields`, `crdtCheckpoints` — for its own rows; they are not the `embedded` component's
 * tables and share no shape with them.
 */
export default defineComponent("embeddedNative");
