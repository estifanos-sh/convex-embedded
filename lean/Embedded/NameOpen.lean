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

The counts are documents read per space and hashes per space, at 1, 10 and 1,000 members, for a
page of 64 spaces in two shapes: one user owning every space (the enterprise bench) and a distinct
owner with distinct members per space. Bytes use per-row sizes stated as parameters; they are
estimates until the enterprise run's split replaces them.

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
  only the sealer (`exact` in `sealable`) checking them: about 8 documents a member at a cold open
  (E1, 2026-12-23). `signs` judges every later entry's signer by the last `Key`'s row for its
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
  /-- The member accounts, the reader's among them. -/
  accounts : List Account
deriving Repr

/-- The entries of an account log: its root and its device. -/
def accountLog : Nat := 2

/-- The audience's log: its root, one `Add` a member, its `Key`s and removals. -/
def logLength (s : Space) : Nat := 1 + s.members + s.keys + s.removals

/-- How the sealer's record is fetched: today's first page of every sender, or by its handle. -/
inductive Fetch where
  | page | handle
deriving DecidableEq, Repr

/-- The documents finding the audience's keyring by its row reads (`keyring.ts`, `#found`), as the
enterprise run measured the step. -/
def findDocs : Nat := 4

def senderDocs (f : Fetch) (s : Space) : Nat :=
  match f with | .page => min s.senders PAGE | .handle => 1

/-- The keyring found, its entries, this account's wrap, the `Key`'s entry, its recipient rows, the
sender records read, then every member's account log not yet held (its keyring row and entries). -/
def docs (f : Fetch) (s : Space) (held : List Account) : Nat :=
  let logs := (s.accounts.eraseDups.filter (fun a => !held.contains a)).length
  findDocs + logLength s + 1 + 1 + s.members + senderDocs f s + logs * (1 + accountLog)

/-- One signature check an entry, then the commitment over every recipient. -/
def hashes (s : Space) : Nat := logLength s + s.members

/-- Estimated bytes a row: an entry, a wrap, a recipient row, a sender record. -/
def entryBytes : Nat := 200
def wrapBytes : Nat := 120
def recipientBytes : Nat := 80
def senderBytes : Nat := 200

def bytes (f : Fetch) (s : Space) (held : List Account) : Nat :=
  let logs := (s.accounts.eraseDups.filter (fun a => !held.contains a)).length
  (1 + logLength s + 1) * entryBytes + wrapBytes + s.members * recipientBytes +
    senderDocs f s * senderBytes + logs * (1 + accountLog) * entryBytes

/-- A page of spaces, the account logs one space read held for the next. -/
def pageCost (cost : Space → List Account → Nat) : List Space → List Account → Nat
  | [], _ => 0
  | s :: rest, held => cost s held + pageCost cost rest (held ++ s.accounts)

def pageSize : Nat := 64

/-- The reader, account 0, owns every space alone or with members it shares across the page. -/
def ownedPage (m : Nat) : List Space :=
  (List.range pageSize).map fun _ =>
    { members := m, keys := 1, removals := 0, senders := m, accounts := List.range m }

/-- Each space has its own owner and its own other members, the reader among them; at least two. -/
def distinctPage (m : Nat) : List Space :=
  (List.range pageSize).map fun i =>
    { members := m, keys := 1, removals := 0, senders := m,
      accounts := 0 :: (List.range (m - 1)).map (fun j => 1 + i * m + j) }

def perSpace (total : Nat) : Nat := total / pageSize

def row (page : Nat → List Space) (f : Fetch) (m : Nat) : Nat × Nat × Nat :=
  (perSpace (pageCost (docs f) (page m) []),
    perSpace (pageCost (bytes f) (page m) []),
    perSpace (pageCost (fun s _ => hashes s) (page m) []))

-- documents, bytes, hashes a space (today's page, by handle); one owner, members shared
#eval [1, 10, 1000].map fun m => (m, row ownedPage .page m, row ownedPage .handle m)
-- documents, bytes, hashes a space (today's page, by handle); a distinct owner and members a space
#eval [2, 10, 1000].map fun m => (m, row distinctPage .page m, row distinctPage .handle m)

end Embedded.NameOpen
