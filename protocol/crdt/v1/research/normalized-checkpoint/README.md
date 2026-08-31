# Normalized-checkpoint executable research

The executable artifacts were promoted to `../../maintenance/checkpoint-normalized-*.json` for
manifest registration. This directory retains only the research notes. The fixtures exercise a
test-only logical checkpoint and do not define a wire format, production storage layout, public
checkpoint or collection operation, or authorization to remove active-epoch state.

The independent TypeScript and Rust source-body oracles adapt the existing normative semantic
references and really retain, validate, and interpret `Group.operations`. Separate normalized-fact
subjects fold a causally closed prefix into family-specific facts and a settlement/causal skeleton,
canonically serialize it, decode it into a new subject, and reopen without the prefix fixture,
source `Group` bodies, or operation arrays. Retry identity retains only a domain-separated SHA-256
digest over length-framed canonical Group JSON. Source lookup is fatal after that boundary.

The TypeScript decoder enforces exact fields and numeric ranges; canonical family/root/frontier,
dependency, coverage, and scalar ordering; semantic-key uniqueness; settlement height,
contributor, operation-class, and priority coherence; container kinds and dynamic owner links;
coverage and stable-topology references; and retained revision/anchor roots. This is bounded
canonical and referential integrity, not a proof that arbitrary bytes encode a semantically valid
production checkpoint. Runtime admission likewise covers the research operation shapes and their
causal same-container references, not a production group validator.

The main fixture compares the listed future delivery orders, older-author retractions, structural
fallback, `group.actor-scoped-visibility` changes, and restore/new-epoch flow with the source-body oracles and
explicit fixture literals. The TypeScript adversarial fixture separately proves that hiding a
creator after a later visible move does not resurrect its sequence element or tree node.

Revision and restore-origin roots participate in the executable restore flow. Durable anchors are
resolved against retained sequence-placement, text-scalar, and tree-placement topology. Replica
roots are retention assertions only: this research defines no acknowledgement, retirement, or
collection policy for them. V1 has no visibility horizon; every ordinary group and visibility fact
remains retained for the field lineage.

The negative subjects are intentional information-boundary witnesses:

- two distinct observed retraction histories have identical visible JSON, yet the same byte-identical
  visibility suffix correctly reveals different values; a visible-JSON-only subject necessarily
  produces the same answer for both; and
- a replay implementation that consults a covered source body fails after normalization removes
  that body.

`../../maintenance/checkpoint-normalized-canonical-output.json` records TypeScript fingerprints plus byte lengths and SHA-256 digests for
both prefix orders, both structural suffix orders, every other listed suffix, and restore. The two
prefix orders and two structural suffix orders are byte-identical. The Rust lane consumes that
artifact, but canonical v3 byte parity remains deliberately failing until its normalized subject is
ported from the earlier frontier shape. Group-fingerprint parity alone does not close that gate.

Passing this proof does not ratify this logical shape, authorize active-epoch collection, or
close production gates for byte encoding, arbitrary-future validation, chunking, resource bounds,
retention policy, or hosted checkpoint installation.
