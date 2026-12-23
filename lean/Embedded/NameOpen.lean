/-!
# What a device verifies before it shows a sealed name, and which sender records it reads for it

The model of the cold open of a sealed name (`docs/spec/sync/sealer.yaml, Asked`) as
`crates/seal/src/log.rs` verifies it, and of the two ways of fetching the sealer's record: today's
ring read, a first page of every sender record under the audience's newest `Key`
(`packages/embedded/src/component/keyring.ts`, `ring`), and a read of the records the value's
handle prefixes (`docs/spec/sync/keys.yaml, Sender`).

The device walks the audience's log: each entry is admitted only when its signer is a device of a
member account at the account generation the `Key` before the entry wraps that account to (the
account's first generation before any `Key`), so membership, removals and the newest `Key` are the
admitted entries' (`docs/spec/sync/keys.yaml, Generation`). A `Key` is admitted only when its
served recipients are the ones its signer committed, they are exactly the log's members, and each
is a public its account log publishes (`Log::rekey`, its `SEAL_MEMBERS` digest and `wrapped`;
`Staged`, `Recipient`): a `Key` may trail an account's newest generation, which only sealing asks
(`sealable`, `Generation`). A sender record is admitted only when its sealer's account was a member
at the generation the record names, and its signing device is a device of exactly the account
generation that `Key`'s row names, anchored in the sealer's account log (`Sender`, `Anchored`).

What is proved, the fetch aside: a record whose sealer was not a member at its generation, removed
before it in particular, is refused (`removed_refused`, `removedSample`), as is one signed by a
device of an account generation other than the one its `Key` names (`staleSample`), and an entry so
signed refuses the log (`staleSignerSample`); a later removal does not reach back
(`superseded_same`, `supersededSample`); a served recipient list other than the one signed refuses
the `Key` (`altered_refused`, `alteredSample`), as does a `Key` omitting a member or wrapping a
public no account log publishes (`omittedSample`, `rogueSample`); an account's rotation after a
`Key` refuses neither the `Key` nor the log, only sealing under it (`rotatedSample`).

What is proved of the fetch: a value opens under the records its handle prefixes exactly when it
opens under every record filed (`handle_sound`, `handle_complete`), and today's first page opens no
value the whole set does not (`page_within`); every record either fetch hands the verifier passes
the same `admitted`, so the handle read refuses everything today's read refuses, a record of a
device of another account generation included (`staleHandleSample`), and opens the value of a
writer past today's first page (`pastPageSample`).

The counts are the documents a cold open reads, part by part, as the `core sealer` gate's
deployment model answers its reads: `#guard` pins them to the gate's 76 and 7,819 at 10 and 1,000
members and to a page of 64 spaces, one owner and its members shared or each space its own.

## Rejected: checking fewer recipients

Three designs that would read fewer rows a `Key` were weighed against this one and rejected
(coordinator, 2026-12-23); none is to be proposed again on cost alone.

* A tree over the `Key`'s recipients, a reader checking only the rows it needs against the signed
  root. It saves nothing at one member, stays proportional to the members because the log carries
  one `Add` a member and is read whole, and lets a reader accept a `Key` that omits a member or
  wraps a removed account, which every reader refuses today: verifiers would disagree on one log
  unless the recipient set were judged at sealing alone.
* A signed membership checkpoint with that tree, a reader verifying the checkpoint at the name's
  generation and the entries after it: about 20 documents a space at 1,000 members against 2,000
  to 5,000. A reader no longer replays the log, so a checkpoint that omits a `Remove` would let a
  dishonest member's device bring a removed account back for every reader until a sealer refused
  it. Today every reader refuses that, and it is not traded for speed.
* Readers no longer checking a `Key`'s recipients against their account logs (`wraps` at read),
  only the sealer (`exact` in `sealable`) checking them: each member's account log, about 4
  documents a member at a cold open (E1, 2026-12-23). `signs` judges every later entry's signer by the last `Key`'s row for its
  account, so a `Key` addressing only its signer's account would leave every later entry signable
  by its devices alone: the audience captured for good, every reader agreeing the log is valid,
  where today the same entry refuses the log. Dropping `wraps` at read needs `signs` to stop
  reading the signer's generation from the `Key`'s row, a change to `Generation`, not a cost cut.
-/

namespace Embedded.NameOpen

/-! ## Verification -/

abbrev Account := Nat
abbrev Public := Nat
abbrev Device := Nat

/-- Each account log's generations, oldest first: the generation's public and its devices. -/
abbrev Accounts := Account → List (Public × List Device)

structure Signer where
  account : Account
  device : Device
deriving DecidableEq, Repr

/-- A `Key`: its generation and the recipient rows its signer committed. -/
structure Key where
  gen : Nat
  signed : List (Account × Public)
deriving DecidableEq, Repr

inductive Op where
  | add (a : Account)
  | remove (a : Account)
  | key (k : Key)
deriving DecidableEq, Repr

structure Entry where
  op : Op
  by_ : Signer
deriving DecidableEq, Repr

/-- A sender record: the device that signed it, its account, and the generation it names. -/
structure Record where
  sealer : Signer
  gen : Nat
deriving DecidableEq, Repr

/-- What the deployment serves: each generation's recipient rows, which it may alter. -/
abbrev Served := Nat → List (Account × Public)

/-- The devices of the generation of account `a` whose public is `p`. -/
def devicesAt (accounts : Accounts) (a : Account) (p : Public) : List Device :=
  ((accounts a).lookup p).getD []

def newest (accounts : Accounts) (a : Account) : Option Public := ((accounts a).getLast?).map (·.1)

/-- The recipients are exactly `members`, each a public its account log publishes (Staged,
Recipient): a `Key` may trail an account's newest generation. -/
def wraps (accounts : Accounts) (members : List Account) (k : Key) : Bool :=
  members.all (fun a => (k.signed.lookup a).isSome) &&
    k.signed.all (fun r => members.contains r.1 && ((accounts r.1).lookup r.2).isSome)

/-- `wraps`, each recipient at its account's newest generation: what sealing asks (Generation). -/
def exact (accounts : Accounts) (members : List Account) (k : Key) : Bool :=
  wraps accounts members k && k.signed.all (fun r => newest accounts r.1 == some r.2)

structure State where
  members : List Account
  last : Option Key
  /-- Each admitted `Key` with the members it was keyed to. -/
  keys : List (Key × List Account)
deriving Repr

/-- Whether `s` may sign the next entry: a device of the account generation the last `Key` wraps
its account to, or of its first generation before any `Key`. -/
def signs (accounts : Accounts) (last : Option Key) (s : Signer) : Bool :=
  match last with
  | none => match accounts s.account with
    | (_, ds) :: _ => ds.contains s.device
    | [] => false
  | some k => match k.signed.lookup s.account with
    | some p => (devicesAt accounts s.account p).contains s.device
    | none => false

def step (served : Served) (accounts : Accounts) (st : State) (e : Entry) : Option State :=
  let member := st.members.contains e.by_.account ||
    (st.members.isEmpty && e.op == .add e.by_.account)
  if !(member && signs accounts st.last e.by_) then none
  else match e.op with
    | .add a => some { st with members := st.members ++ [a] }
    | .remove a => some { st with members := st.members.filter (· != a) }
    | .key k =>
        if decide (served k.gen = k.signed) && wraps accounts st.members k &&
            (k.signed.lookup e.by_.account).isSome then
          some { st with last := some k, keys := st.keys ++ [(k, st.members)] }
        else none

def verify (served : Served) (accounts : Accounts) (log : List Entry) : Option State :=
  log.foldlM (step served accounts) ⟨[], none, []⟩

/-- A record is admitted under the verified log: its sealer's account a member at its `Key`, its
device one of the account generation that `Key`'s row names, and the reader's own row there. -/
def admitted (accounts : Accounts) (reader : Account) (st : State) (r : Record) : Bool :=
  match st.keys.find? (fun e => e.1.gen == r.gen) with
  | none => false
  | some (k, members) =>
      members.contains r.sealer.account && (k.signed.lookup reader).isSome &&
        match k.signed.lookup r.sealer.account with
        | some p => (devicesAt accounts r.sealer.account p).contains r.sealer.device
        | none => false

def admit (served : Served) (accounts : Accounts) (reader : Account) (log : List Entry)
    (r : Record) : Bool :=
  match verify served accounts log with
  | none => false
  | some st => admitted accounts reader st r

/-- What a device checks before it seals under the newest `Key`. -/
def sealable (accounts : Accounts) (st : State) : Bool :=
  match st.keys.getLast? with
  | none => false
  | some (k, members) => exact accounts members k

theorem removed_refused (accounts : Accounts) (reader : Account) (st : State) (r : Record) (k : Key)
    (members : List Account) (hk : st.keys.find? (fun e => e.1.gen == r.gen) = some (k, members))
    (h : members.contains r.sealer.account = false) :
    admitted accounts reader st r = false := by
  unfold admitted
  rw [hk]
  simp only [h, Bool.false_and]

theorem altered_refused (served : Served) (accounts : Accounts) (st : State) (k : Key) (by_ : Signer)
    (h : served k.gen ≠ k.signed) : step served accounts st ⟨.key k, by_⟩ = none := by
  simp [step, h]

theorem step_keys (served : Served) (accounts : Accounts) (st st' : State) (e : Entry)
    (h : step served accounts st e = some st') : st.keys <+: st'.keys := by
  unfold step at h
  dsimp only at h
  split at h
  · simp at h
  · cases hop : e.op with
    | add a =>
        rw [hop] at h; simp only [Option.some.injEq] at h; subst h; exact List.prefix_refl _
    | remove a =>
        rw [hop] at h; simp only [Option.some.injEq] at h; subst h; exact List.prefix_refl _
    | key k =>
        rw [hop] at h
        dsimp only at h
        split at h
        · simp only [Option.some.injEq] at h; subst h; exact List.prefix_append _ _
        · simp at h

theorem fold_keys (served : Served) (accounts : Accounts) (log : List Entry) :
    ∀ (st st' : State), log.foldlM (step served accounts) st = some st' → st.keys <+: st'.keys := by
  induction log with
  | nil => intro st st' h; simp at h; subst h; exact List.prefix_refl _
  | cons e rest ih =>
      intro st st' h
      simp only [List.foldlM_cons] at h
      cases hs : step served accounts st e with
      | none => simp [hs] at h
      | some mid =>
          simp [hs] at h
          exact (step_keys served accounts st mid e hs).trans (ih mid st' h)

/-- The entries after a verified log extend its `Key`s, so a record whose generation the log
already holds is admitted, or refused, alike: a later removal does not reach back. -/
theorem superseded_same (accounts : Accounts) (reader : Account) (st st' : State) (r : Record)
    (hp : st.keys <+: st'.keys) (hk : (st.keys.find? (fun e => e.1.gen == r.gen)).isSome) :
    admitted accounts reader st' r = admitted accounts reader st r := by
  obtain ⟨rest, hrest⟩ := hp
  have : st'.keys.find? (fun e => e.1.gen == r.gen) = st.keys.find? (fun e => e.1.gen == r.gen) := by
    rw [← hrest, List.find?_append]
    cases h : st.keys.find? (fun e => e.1.gen == r.gen) with
    | none => simp [h] at hk
    | some x => simp
  simp [admitted, this]

/-! Accounts 0 (the reader), 1 (the owner and sealer) and 2. Account 1 has two generations: public
11 with device 100, then public 21 with device 200. Each other account `a` has one, public `10 + a`
with device `100 + a`. -/

def sampleAccounts : Accounts := fun a =>
  if a = 1 then [(11, [100]), (21, [200])] else [(10 + a, [100 + a])]

def owner : Signer := ⟨1, 100⟩

def sampleKey : Key := ⟨1, [(0, 10), (1, 21), (2, 12)]⟩

def sampleLog : List Entry :=
  [⟨.add 1, owner⟩, ⟨.add 0, owner⟩, ⟨.add 2, owner⟩, ⟨.key sampleKey, owner⟩]

def honest : Served := fun _ => sampleKey.signed

theorem openedSample : admit honest sampleAccounts 0 sampleLog ⟨⟨1, 200⟩, 1⟩ = true := by decide

/-- Signed by account 1's device of its earlier generation, which the `Key` does not name: refused,
though that device belongs to the account. -/
theorem staleSample : admit honest sampleAccounts 0 sampleLog ⟨⟨1, 100⟩, 1⟩ = false := by decide

/-- The deployment swaps account 2's public: the `Key` is refused, whoever seals. -/
theorem alteredSample :
    admit (fun _ => [(0, 10), (1, 21), (2, 99)]) sampleAccounts 0 sampleLog ⟨⟨1, 200⟩, 1⟩ = false := by
  decide

/-- A `Key` omitting member 2: refused. -/
theorem omittedSample :
    let k : Key := ⟨1, [(0, 10), (1, 21)]⟩
    let log : List Entry := [⟨.add 1, owner⟩, ⟨.add 0, owner⟩, ⟨.add 2, owner⟩, ⟨.key k, owner⟩]
    admit (fun _ => k.signed) sampleAccounts 0 log ⟨⟨1, 200⟩, 1⟩ = false := by
  decide

/-- A `Key` wrapping account 2 to a public no account log publishes: refused. -/
theorem rogueSample :
    let k : Key := ⟨1, [(0, 10), (1, 21), (2, 99)]⟩
    let log : List Entry := [⟨.add 1, owner⟩, ⟨.add 0, owner⟩, ⟨.add 2, owner⟩, ⟨.key k, owner⟩]
    admit (fun _ => k.signed) sampleAccounts 0 log ⟨⟨1, 200⟩, 1⟩ = false := by
  decide

/-- Account 0 rotates to a second generation after the `Key`: the log and the name are admitted;
only sealing waits for a `Key` wrapping account 0's newest. -/
theorem rotatedSample :
    let rotated : Accounts := fun a => if a = 0 then [(10, [100]), (30, [300])] else sampleAccounts a
    admit honest rotated 0 sampleLog ⟨⟨1, 200⟩, 1⟩ = true ∧
      (verify honest rotated sampleLog).map (sealable rotated) = some false := by
  decide

/-- Account 2 removed before the `Key`, and a record of its device under it: refused. -/
theorem removedSample :
    let k : Key := ⟨1, [(0, 10), (1, 21)]⟩
    let log : List Entry :=
      [⟨.add 1, owner⟩, ⟨.add 0, owner⟩, ⟨.add 2, owner⟩, ⟨.remove 2, owner⟩, ⟨.key k, owner⟩]
    admit (fun _ => k.signed) sampleAccounts 0 log ⟨⟨2, 102⟩, 1⟩ = false := by
  decide

/-- Account 2's record under the first `Key`, account 2 removed and the audience re-keyed after it
(by the owner's device of generation 21, as the first `Key` names): admitted. -/
theorem supersededSample :
    let k2 : Key := ⟨2, [(0, 10), (1, 21)]⟩
    let log : List Entry := sampleLog ++ [⟨.remove 2, ⟨1, 200⟩⟩, ⟨.key k2, ⟨1, 200⟩⟩]
    admit (fun g => if g = 1 then sampleKey.signed else k2.signed) sampleAccounts 0 log
      ⟨⟨2, 102⟩, 1⟩ = true := by
  decide

/-- An entry after the `Key` signed by the owner's device of its earlier generation refuses the
log (Generation). -/
theorem staleSignerSample :
    admit honest sampleAccounts 0 (sampleLog ++ [⟨.remove 2, owner⟩]) ⟨⟨1, 200⟩, 1⟩ = false := by
  decide

/-! ## Fetching the sealer's record -/

/-- A read answers at most this many entries, recipients or sender records (`Asked`). -/
def PAGE : Nat := 256

/-- A sender record as filed: its sender key's id, the handle that id begins with, and what it
claims. A filed id need not be one the record verifies under: a member can file bytes under an id
it chose. -/
structure Filed where
  key : Nat
  handle : Nat
  record : Record
deriving DecidableEq, Repr

/-- A value: the sender key it is sealed under and the handle its envelope names. -/
structure Sealed where
  key : Nat
  handle : Nat
deriving DecidableEq, Repr

/-- The value opens under a fetched record whose key is its key and which the verified log
admits. -/
def opened (ok : Record → Bool) (fetched : List Filed) (v : Sealed) : Bool :=
  fetched.any (fun f => f.key == v.key && ok f.record)

/-- Today's ring read: the first `n` records under the `Key`, in id order, `PAGE` of them. -/
def page (n : Nat) (filed : List Filed) : List Filed := filed.take n

/-- The read by handle: every record the handle prefixes, paged from the prefix until a page
comes back short (`Sender`). -/
def byHandle (filed : List Filed) (h : Nat) : List Filed := filed.filter (·.handle == h)

theorem handle_sound (ok : Record → Bool) (filed : List Filed) (v : Sealed) :
    opened ok (byHandle filed v.handle) v = true → opened ok filed v = true := by
  simp only [opened, byHandle, List.any_eq_true, List.mem_filter]
  rintro ⟨f, ⟨hf, _⟩, h⟩
  exact ⟨f, hf, h⟩

/-- A record genuinely of the value's key begins with the value's handle, so reading by handle
misses none that could open it. -/
theorem handle_complete (ok : Record → Bool) (filed : List Filed) (v : Sealed)
    (prefixed : ∀ f ∈ filed, f.key = v.key → f.handle = v.handle) :
    opened ok filed v = true → opened ok (byHandle filed v.handle) v = true := by
  simp only [opened, byHandle, List.any_eq_true, List.mem_filter, Bool.and_eq_true, beq_iff_eq]
  rintro ⟨f, hf, hk, hok⟩
  exact ⟨f, ⟨hf, prefixed f hf hk⟩, hk, hok⟩

theorem page_within (ok : Record → Bool) (n : Nat) (filed : List Filed) (v : Sealed) :
    opened ok (page n filed) v = true → opened ok filed v = true := by
  simp only [opened, page, List.any_eq_true]
  rintro ⟨f, hf, h⟩
  exact ⟨f, List.mem_of_mem_take hf, h⟩

def sampleOk : Record → Bool := admit honest sampleAccounts 0 sampleLog

/-- The value's writer filed under its handle, beside a record of the same account by its
earlier generation's device under the same handle: the stale one opens nothing either way, the
writer's opens it either way. -/
theorem staleHandleSample :
    let filed : List Filed := [⟨7, 3, ⟨⟨1, 100⟩, 1⟩⟩, ⟨8, 3, ⟨⟨1, 200⟩, 1⟩⟩]
    opened sampleOk (byHandle filed 3) ⟨7, 3⟩ = false ∧
      opened sampleOk (page PAGE filed) ⟨7, 3⟩ = false ∧
      opened sampleOk (byHandle filed 3) ⟨8, 3⟩ = true ∧
      opened sampleOk (page PAGE filed) ⟨8, 3⟩ = true := by
  decide

/-- The writer's record past the first page, a page of two standing for `PAGE`: the page opens
nothing, the read by handle opens the value. -/
theorem pastPageSample :
    let filed : List Filed := [⟨0, 1000, ⟨⟨2, 102⟩, 1⟩⟩, ⟨1, 1001, ⟨⟨2, 102⟩, 1⟩⟩, ⟨2, 5, ⟨⟨1, 200⟩, 1⟩⟩]
    opened sampleOk (page 2 filed) ⟨2, 5⟩ = false ∧
      opened sampleOk (byHandle filed 5) ⟨2, 5⟩ = true := by
  decide

/-! ## Counting -/

/-- One space as the reader meets it on a cold first answer. -/
structure Space where
  members : Nat
  keys : Nat
  removals : Nat
  /-- Sender records filed under the newest `Key`. -/
  senders : Nat
  /-- The audience's owner, whose user the reader finds once to read its sealer's record. -/
  owner : Account
  /-- The member accounts other than the reader's, each with an account log it reads. -/
  accounts : List Account
deriving Repr

/-- The entries of an account log in the gate's fixture: its root, its `Key` and its device's. -/
def accountLog : Nat := 3

/-- The audience's log: its root, which adds its owner, one `Add` each other member, its `Key`s and
removals. -/
def logLength (s : Space) : Nat := s.members + s.keys + s.removals

def cdiv (a b : Nat) : Nat := (a + b - 1) / b

/-- A log read from its kept tip, which each read answers again (`docs/spec/sync/keys.yaml,
Split`): the first read takes `PAGE` entries, each later one `PAGE - 1` past the tip. -/
def logReads (n : Nat) : Nat := if n ≤ PAGE then 1 else 1 + cdiv (n - PAGE) (PAGE - 1)

/-- The entries those reads answer, the tip once more a later read. -/
def logEntries (n : Nat) : Nat := n + logReads n - 1

/-- How the sealer's record is fetched: today's first page of every sender, or by its handle. -/
inductive Fetch where
  | page | handle
deriving DecidableEq, Repr

def senderDocs (f : Fetch) (s : Space) : Nat :=
  match f with | .page => min s.senders PAGE | .handle => 1

/-- The ring's one answer besides its entries (`keyring.ts`, `ring`): the keyring row, this
account's wrap, the newest `Key`'s entry and first page of recipients read one row past it
(`#recipientsOf`), and the sender records. -/
def ringAnswer (f : Fetch) (s : Space) : Nat :=
  1 + 1 + (1 + min s.members (PAGE + 1)) + senderDocs f s

/-- Whether the log runs past the ring's page, so that its `Key` arrives by its entries read. -/
def continued (s : Space) : Bool := PAGE < logLength s

/-- The ring once, its first page of entries, and a log past it continued as its own entries read
from the kept tip with the wrap read on its own (`docs/spec/sync/sealer.yaml, Asked`). -/
def ring (f : Fetch) (s : Space) : Nat :=
  ringAnswer f s + logEntries (logLength s) + (if continued s then 1 else 0)

/-- A `Key`'s recipient rows, a page a read: the `Key`'s entry, then a page and one row past it,
the last page what is left. -/
def recipientRows (rows : Nat) : Nat :=
  let pages := cdiv rows PAGE
  pages + rows + (pages - 1)

/-- The recipient reads after the ring: the rows past its page, or, where the `Key` came by a
continued entries read, which the ring's page preceded and so was dropped, every row. -/
def recipientPages (s : Space) : Nat :=
  if continued s then recipientRows s.members
  else if s.members ≤ PAGE then 0 else recipientRows (s.members - PAGE)

/-- One space's documents beside what the page reads once: its ring answers, the recipient pages
after them, each account log not yet held (read from its root, then again from its tip once it
advanced, `Split`), the audience's log read again from its tip, the sealer's record read by its
handle (the ring's records arrive before the log verifies, so a cold open drops them), and the
owner's user where its log is not held. -/
def docs (f : Fetch) (s : Space) (held : List Account) : Nat :=
  let logs := (s.accounts.eraseDups.filter (fun a => !held.contains a)).length
  ring f s + recipientPages s + logs * (accountLog + 1) + 1 + 1 +
    (if held.contains s.owner then 0 else 1)

/-- One signature check an entry, then the commitment over every recipient. -/
def hashes (s : Space) : Nat := logLength s + s.members

/-- A page of spaces, the account logs one space read held for the next. -/
def pageCost (cost : Space → List Account → Nat) : List Space → List Account → Nat
  | [], _ => 0
  | s :: rest, held => cost s held + pageCost cost rest (held ++ s.accounts)

/-- What a page reads once: `find`, and the reader's own log from its tip, twice. -/
def pageOnce : Nat := 3

def pageDocs (f : Fetch) (spaces : List Space) : Nat := pageOnce + pageCost (docs f) spaces []

def pageSize : Nat := 64

/-- The gate's audience (`bench/core/src/scale/sealer/opened.rs`): an owner, account 1, and its
`m - 1` other members, the reader among them, every member a sender. -/
def gated (m : Nat) : Space :=
  { members := m, keys := 1, removals := 0, senders := m, owner := 1,
    accounts := (List.range m).map (· + 1) |>.filter (· != 2) }

/-- One owner, account 1, and the same members in every space of the page; the reader, account 0,
is no sender. -/
def sharedPage (m : Nat) : List Space :=
  (List.range pageSize).map fun _ =>
    { members := m, keys := 1, removals := 0, senders := m - 1, owner := 1,
      accounts := (List.range (m - 1)).map (· + 1) }

/-- Each space has its own owner and its own other members, the reader among them. -/
def distinctPage (m : Nat) : List Space :=
  (List.range pageSize).map fun i =>
    { members := m, keys := 1, removals := 0, senders := m - 1, owner := 1 + i * m,
      accounts := (List.range (m - 1)).map (fun j => 1 + i * m + j) }

-- The counts the gate measures (`core sealer`, a cold open of one sealed name at 10 and 1,000
-- members), and a page of 64 measured on the same deployment model.
#guard pageDocs .page [gated 10] = 76
#guard pageDocs .page [gated 1000] = 6530
#guard pageDocs .page (sharedPage 10) = 2280
#guard pageDocs .page (sharedPage 1000) = 165920
#guard pageDocs .page ((distinctPage 1000).take 8) = 52219

/-! ## Turns

A turn is one round of the reads the device asks and the answers they take. Each later entries
page is cut from the kept tip as a serial read is (`logReads`), so asking the pages at once reads
the same documents and moves only when they are asked. -/

/-- How a log past the ring's page and its `Key`'s recipient pages are asked: each page once the
one before it answered, or every page once the ring answered the log's length and the entries named
every member. -/
inductive Asked where
  | serial | paged
deriving DecidableEq, Repr

/-- The turns a cold open of one space takes: the ring; the log's later pages, each its own turn
or all in one; the account logs the last page named with the recipient pages, each its own turn or
all in one; and the sealer's record once the log verifies. A log within the ring's page holds its
recipients' first page, so its account logs take one turn. The paged count is the design's
four turns, a constant this model states and does not derive: the `TURNS` gate counts them. -/
def turns (a : Asked) (s : Space) : Nat :=
  if continued s then
    match a with
    | .serial => logReads (logLength s) + cdiv s.members PAGE + 1
    | .paged => 1 + 1 + 1 + 1
  else 1 + 1 + 1

-- The gate's turns (`core sealer`, keyring turns at 10 and 1,000 members): today's, and the
-- `TURNS` the paged asking is held to.
#guard turns .serial (gated 10) = 3
#guard turns .serial (gated 1000) = 9
#guard turns .paged (gated 10) = 3
#guard turns .paged (gated 1000) = 4
-- Paged turns stay four however many members, serial ones grow with them.
#guard turns .paged (gated 100000) = 4
#guard turns .serial (gated 100000) = 785

-- documents a space, today's page and by handle
#eval [10, 1000].map fun m =>
  (m, pageDocs .page [gated m], pageDocs .handle [gated m],
    pageDocs .page (sharedPage m) / pageSize, pageDocs .page (distinctPage m) / pageSize)

end Embedded.NameOpen
