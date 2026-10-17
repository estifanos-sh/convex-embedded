# Identities

`runnerId` routes a transient local browser or process. `replicaId` is a durable internal delivery
identity, one a partition, which a reclaim replaces. A `writer` authors records: a replica's is
derived from its `replicaId` (`Writer::replica`) and numbers every record of the replica, across its
fields, with its one counter; the deployment's are a field's hosted writer and a record's Head
writer. `mutationId` names one mutation from its commit to its receipt. `convexClientHeader` is
only the `Convex-Client` header value. Applications never create, persist, or authorize with any of
them.
