// The stub core's operations, as `examples/probe/stub.rs` answers them. Each port call answers a
// promise already settled.
const GET = 0;
const TAKE = 1;
const PATCH = 0;
const INSERT = 1;

const port = () => globalThis.__port;

class Query {
  constructor(table) {
    this.table = table;
  }

  withIndex() {
    return this;
  }

  take(limit) {
    return port().read(TAKE, [this.table, limit]);
  }
}

export const db = {
  get: (id) => port().read(GET, id),
  query: (table) => new Query(table),
  insert: (table, value) => port().write(INSERT, [table, value]),
  patch: (id, value) => port().write(PATCH, [id, value]),
};
