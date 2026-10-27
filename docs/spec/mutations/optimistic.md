# Optimistic

`client.mutation(ref, args, { optimisticUpdate })` and `useMutation`'s `withOptimisticUpdate`.

## Plain

The update runs as Convex's client runs it (`optimistic_updates_impl.ts`) only for a plain mutation
the deployment runs: from routing until return, laid over query results and rerun in order over each
result that lands; a query it set reads its value (`undefined` loading).

## Device

A replicated or local mutation's update never runs: its commit answers every watch it changes before
it returns, so nothing renders a value the commit replaces.

## Lifted

A plain mutation's update is lifted when it returns, once the deployment's queries reflect it; a
replicated query reflects it when pages bring the write back.
