# Vendored `convex` 0.10.4

Vendored from crates.io so the embedded remote driver can diverge where the hosted-client
contract and the replication contract differ. Bump procedure: re-vendor the upstream release,
then re-apply every item below and run `cargo test -p remote`.

## Divergences

1. `src/base_client/request_manager.rs` — `RequestManager::update_request` notifies a
   mutation's result on its `MutationResponse` instead of holding it until a `Transition` at or
   after the mutation's timestamp. Upstream holds so that a caller's subscribed queries already
   reflect the write when the mutation promise resolves; the embedded driver writes the
   settlement from the response and applies pages independently, so the hold only added every
   subscribed query's re-execution to the settlement path. `remove_and_notify_completed` stays
   as a no-op safety net.

2. `src/base_client/mod.rs` — `BaseConvexClient::mutation_with_request_id` returns the
   session request id alongside the result receiver. The driver reads the raw
   `MutationResponse` for that id to take the commit timestamp, which orders the settlement's
   authoritative projection against pull pages; `mutation` is unchanged and delegates to it.
