# Quarantined replay-bundle research

Everything in this directory is non-normative and quarantined. It is excluded from `manifest.json`,
does not amend repository law, cannot close an implementation gate, and is not evidence that Convex
subtransactions, error serialization, retries, OCC, or bounded removal behave as modeled.

`replay-bundle.json` is a deliberately small executable research model. Version 3 derives
`IdentityKeyV1`, `OuterOwnerV1`, and `pf1_` annotations from authenticated fixture inputs rather
than accepting them as bundle claims. It also uses composite `(lineage, groupId)` member keys and
models unresolved provisional aliases separately from active fields. It models only these decisions:

Readable `lineage`, `groupId`, and bundle names remain fixture-local labels, not production identity
spellings or codec evidence. Composite keys in the subject are collision-free tuples rather than
delimiter-concatenated durable encodings.

- the full outer settlement is the removable whole-mutation idempotency record, with no permanent
  skeleton; after acknowledged removal an ordinary-only or mixed replay is a new execution, exact
  applied groups are no-ops, exact rejected groups reproduce, and ordinary effects run again;
- only reached, authorized, identity-admitted members establish actor/new-group rows; a later actor
  or existing-group conflict rolls speculative prior rows back, leaves every new member outer-only,
  and cannot overwrite an immutable binding;
- application refusal rolls every speculative group/actor/alias write back, while semantic CRDT
  failure persists newly admitted prior `bundleRejected` rows and a newly admitted failing member's
  exact code without rewriting existing rows; an exact existing applied row is reported as applied
  from `existingGroup`, while an exact existing rejected row reproduces its stored code;
- same-lineage internal dependencies require an earlier admitted bundle member, and same-lineage
  external dependencies require an available hosted terminal receipt; cross-lineage dependencies
  remain invalid even when such a receipt exists;
- hosted lineage is the immutable sum of final address or retained provisional alias, and the first
  alias mapping requires a matching same-transaction insert;
- actor binding is only `(lineage, ActorIdV1) -> IdentityKeyV1`;
- missing external provenance and private abort publish nothing;
- the persisted group-code union is closed; detailed `invalidGroup` diagnosis is a bounded
  nonpersisted cause; and
- current removal is tombstone-first and bounded, while superseded custom state requires a
  self-contained active restore.

The model's acknowledgement step removes only its modeled hosted settlement. It has no local outbox
or official-client envelope and therefore does not prove the required local deletion/no-reoffer
half of the horizon.

The model intentionally has no production component tables, handlers, wire codec, merge kernel,
Convex scheduler, or browser/local-store implementation. Its private-abort case is a state-machine
assertion, not proof that an application catch cannot swallow or forge a serialized Convex error.
Its removal case is not proof of transaction limits, index pagination, crash recovery, or race
serialization. Every such claim remains an open real-Convex gate in `IMPLEMENTATION-GATE.md` and
`REPLAY-BUNDLE.md`.

Mutation tests reject the prior misleading behaviors: transport metadata in `OuterOwner`, invented
persisted rejection codes, delimiter-readable provisional identities, delimiter-colliding composite
keys, incoherent initial actor/receipt rows, dependency-order shortcuts, relabeling an exact applied
row as rejected, and an `OuterOwnerV1` not paired with its authenticated identity vector. Passing
these tests only proves the research model is internally consistent with the selected contract.
