/-!
# A sealed file's grants

The model of a proposed design, before any port: each sealed file has its own random key, and a
grant seals that key to one vault (`docs/spec/fields/sealed.yaml`, File, Audience). The deployment
keeps one grant a file and vault while a row of the vault names the file, and refuses a write that
leaves a row naming a file its vault holds no grant of. A device opens a file by the grant its
row's vault holds, under a sender record the deployment or a link gave it
(`docs/spec/sync/keys.yaml`, Sender).

A file's digest is its key and content, so two files share one only if both are equal. A grant's
additional data names the digest and vault it was sealed over (`over`, `home`), which only a
device that opens it checks, against the bytes it hashed itself, never a digest it was told: the
deployment holds no key, so `admits` never reads either field.
It reads what the push states in the clear: the file, the vault, a digest and a sender's handle.
The account that pushes is the push's authenticated one, and a record's signer is resolved to an
account by the devices the deployment's keyring logs admit when it commits.

`Design` states what is checked, so the design of today and each weaker check are played beside
the proposed one. Whether the application's own handler refuses a removed member is not modelled:
every push here is one its handler took.

The model holds one table and field and one generation of each vault. The design keys and binds a
grant by table and field too, and a record names its generation, so a grant is not reused across
either as it would be here.

What is proved: a row the proposed design lands has a grant whose sender record is filed, or whose
vault a push rooted (`landed`), where the model does not track whether that record ever follows;
once it is filed, members agree on the row, whatever records their links brought (`agree`), and
before that they may not; a device that carries its grant
is never refused, whatever was reaped meanwhile (`carried_lands`); a digest stated in the clear
refuses nothing a hostile device cannot restate (`stated_free`); and a write's work is bounded
whatever the file's size and the deployment's state (`write_bounded`), where sealing the file
again grows with it (`reseal_grows`).
-/

namespace Embedded.Granted

structure Digest where
  key : Nat
  content : Nat
deriving DecidableEq, Repr

structure File where
  id : Nat
  digest : Digest
deriving DecidableEq, Repr

/-- A sender record: the vault whose keyring holds it, its handle, the device it names as its
signer, and whether that device's signature verifies. -/
structure Rec where
  vault : Nat
  handle : Nat
  signer : Nat
  valid : Bool
deriving DecidableEq, Repr

structure Grant where
  file : Nat
  vault : Nat
  stated : Digest
  handle : Nat
  /-- Sealed additional data, which no deployment check reads. -/
  over : Digest
  home : Nat
deriving DecidableEq, Repr

structure Row where
  id : Nat
  vault : Nat
  file : Nat
deriving DecidableEq, Repr

structure Device where
  key : Nat
  user : Nat
deriving DecidableEq, Repr

structure Deployment where
  /-- Each account's current devices. -/
  devices : List Device
  files : List File
  records : List Rec
  grants : List Grant
  rows : List Row
deriving DecidableEq, Repr

/-- What a run did: a record of a device, or a handler the deployment ran with none. -/
inductive Author where
  | device (user : Nat)
  | deployment
deriving DecidableEq, Repr

structure Push where
  author : Author
  /-- The row as the deployment's own run leaves it. -/
  row : Row
  carried : List Grant
  /-- The vault whose root the push carries, its sender records trailing
  (`docs/spec/sync/keys.yaml`, Borne). -/
  rooted : Option Nat
deriving DecidableEq, Repr

structure Design where
  /-- The deployment refuses a write with no valid grant. -/
  checked : Bool
  /-- It compares the digest the push states with the file's. -/
  digest : Bool
  /-- A first grant's sender record names a current device of the pushing account. -/
  account : Bool
  /-- A record is filed only once its signature verifies and its signer is the caller's. -/
  verified : Bool
  /-- A grant's additional data names its file's digest, so a device refuses it for another. -/
  bound : Bool
deriving DecidableEq, Repr

def today : Design := ⟨false, false, false, false, true⟩
def unbound : Design := ⟨true, false, false, false, false⟩
def digested : Design := ⟨true, true, false, false, true⟩
def proposed : Design := ⟨true, false, true, true, true⟩

def Grant.of (g : Grant) (file vault : Nat) : Bool := g.file == file && g.vault == vault

def Deployment.granted (d : Deployment) (file vault : Nat) : Option Grant :=
  d.grants.find? (·.of file vault)

def Deployment.filed (d : Deployment) (g : Grant) : Bool :=
  d.records.any fun r => r.vault == g.vault && r.handle == g.handle && r.valid

def signs (d : Deployment) (author : Author) (r : Rec) : Bool :=
  match author with
  | .device user => d.devices.any fun k => k.key == r.signer && k.user == user
  | .deployment => false

/-- Whether a carried grant may be a file's first in its vault. -/
def admits (s : Design) (d : Deployment) (p : Push) (g : Grant) : Bool :=
  (!s.digest || d.files.any fun f => f.id == g.file && f.digest == g.stated) &&
  (p.rooted == some g.vault ||
    d.records.any fun r =>
      r.vault == g.vault && r.handle == g.handle && (!s.account || signs d p.author r))

inductive Verdict where
  | landed | moved | unheld
deriving DecidableEq, Repr

/-- The grant a write leaves its row under: the one its vault holds, else the first one carried
that is admitted. -/
def chosen (s : Design) (d : Deployment) (p : Push) : Option Grant :=
  match d.granted p.row.file p.row.vault with
  | some g => some g
  | none => p.carried.find? fun g =>
      g.of p.row.file p.row.vault && (!s.checked || admits s d p g)

def verdict (s : Design) (d : Deployment) (p : Push) : Verdict :=
  if s.checked && (chosen s d p).isNone then
    match p.author with
    | .device _ => .moved
    | .deployment => .unheld
  else .landed

def Deployment.names (rows : List Row) (g : Grant) : Bool :=
  rows.any fun r => g.of r.file r.vault

/-- A landed write replaces its row, adds the vault's first grant of the file, and reaps each
grant no row names. -/
def step (s : Design) (d : Deployment) (p : Push) : Deployment :=
  if verdict s d p = .landed then
    let rows := p.row :: d.rows.filter (·.id != p.row.id)
    let grants := match chosen s d p with
      | some g => g :: d.grants.filter (· != g)
      | none => d.grants
    { d with rows, grants := grants.filter (Deployment.names rows) }
  else d

/-- A record the account `user` files. -/
def file (s : Design) (d : Deployment) (user : Nat) (r : Rec) : Deployment :=
  if !s.verified || (r.valid && signs d (.device user) r) then
    { d with records := r :: d.records }
  else d

/-- What a device pushes for a file it names: a grant it seals itself, or, not holding the file's
key, the refusal of its call before anything is pushed. -/
def offer (holds : Bool) (f : File) (vault handle : Nat) : Except Verdict Grant :=
  if holds then .ok ⟨f.id, vault, f.digest, handle, f.digest, vault⟩ else .error .unheld

/-- A row deleted, and each grant no row then names. -/
def remove (d : Deployment) (id : Nat) : Deployment :=
  let rows := d.rows.filter (·.id != id)
  { d with rows, grants := d.grants.filter (Deployment.names rows) }

inductive Read where
  | opened (content : Nat) | forged | unheld
deriving DecidableEq, Repr

/-- What a member of the row's vault reads, holding the deployment's records and those a link
brought. -/
def read (s : Design) (d : Deployment) (link : List Rec) (row : Row) : Read :=
  match d.granted row.file row.vault, d.files.find? (·.id == row.file) with
  | some g, some f =>
    if !(d.records ++ link).any fun r =>
        r.vault == g.vault && r.handle == g.handle && r.valid then .unheld
    else if g.home != row.vault || g.over.key != f.digest.key then .forged
    else if s.bound && g.over != f.digest then .forged
    else .opened f.digest.content
  | _, _ => .unheld

/-! ## The histories -/

def alice := 1
def bob := 2
def vault := 10
def other := 11
/-- Alice's file, and Bob's new content under the key he learned by opening it. -/
def x : File := ⟨100, ⟨7, 1⟩⟩
def z : File := ⟨101, ⟨7, 666⟩⟩
def aliceKey := 1001
def bobKey := 1002
def ofAlice : Rec := ⟨vault, 50, aliceKey, true⟩
def aliceElsewhere : Rec := ⟨other, 51, aliceKey, true⟩
/-- Bob's record of the vault, drawn offline and refused for his removal. -/
def late : Rec := ⟨vault, 60, bobKey, true⟩

def grantX : Grant := ⟨x.id, vault, x.digest, ofAlice.handle, x.digest, vault⟩
def base : Deployment :=
  ⟨[⟨aliceKey, alice⟩, ⟨bobKey, bob⟩], [x, z], [ofAlice, aliceElsewhere], [grantX],
    [⟨1, vault, x.id⟩]⟩

/-- Alice's grant bytes named as Z's, with Z's true digest stated in the clear. -/
def copied : Push :=
  ⟨.device bob, ⟨2, vault, z.id⟩, [{ grantX with file := z.id, stated := z.digest }], none⟩

/-- Bound to no file, a removed member's new content reads as Alice's. -/
theorem copied_unbound :
    verdict unbound base copied = .landed ∧
    read unbound (step unbound base copied) [] copied.row = .opened 666 := by decide

/-- Bound, and the stated digest compared: the write still lands, and no member opens it. -/
theorem copied_digested :
    verdict digested base copied = .landed ∧
    read digested (step digested base copied) [] copied.row = .forged := by decide

theorem copied_refused : verdict proposed base copied = .moved := by decide

/-- A vault Bob's own push roots, and a record he claims Alice's device signed there. -/
def fresh := 12
def claimed : Rec := ⟨fresh, 70, aliceKey, false⟩
def carriedRoot : Push :=
  ⟨.device bob, ⟨5, fresh, z.id⟩, [⟨z.id, fresh, z.digest, claimed.handle, z.digest, fresh⟩],
    some fresh⟩

/-- The carried-root variant: the claimed record is filed only where its signature is not
verified, and under the proposed design no member ever opens the file it names. -/
theorem carried_root :
    claimed ∈ (file unbound base bob claimed).records ∧
    file proposed base bob claimed = base ∧
    verdict proposed base carriedRoot = .landed ∧
    read proposed (file proposed (step proposed base carriedRoot) bob claimed) [] carriedRoot.row
      = .unheld := by decide

/-- Alice's grant of her own file, copied into the vault Bob's push roots, and the record of the
same handle she files there once he seats her. -/
def rootedCopy : Push :=
  ⟨.device bob, ⟨6, fresh, x.id⟩, [{ grantX with vault := fresh }], some fresh⟩
def seated : Rec := ⟨fresh, ofAlice.handle, aliceKey, true⟩

/-- Her record is filed and names the grant, and its file and digest are the true ones: the vault
root it was sealed over alone keeps it unopened. -/
theorem carried_root_seated :
    let landed := step proposed base rootedCopy
    let after := file proposed landed alice seated
    verdict proposed base rootedCopy = .landed ∧
    seated ∈ after.records ∧
    read proposed landed [] rootedCopy.row = .unheld ∧
    read proposed after [] rootedCopy.row = .forged := by decide

/-- A root carried for one vault admits no grant of another. -/
theorem carried_root_elsewhere :
    verdict proposed base { copied with rooted := some fresh } = .moved := by decide

/-- A device removed from its account signs for it no more. -/
theorem removed_device :
    verdict proposed { base with devices := [⟨bobKey, bob⟩], grants := [] }
      ⟨.device alice, ⟨3, vault, x.id⟩, [grantX], none⟩ = .moved := by decide

/-- A member's own grant over another digest lands under his own name, and nobody opens it. -/
theorem own_junk :
    let d := { base with records := late :: base.records }
    let p : Push := ⟨.device bob, ⟨2, vault, z.id⟩,
      [⟨z.id, vault, z.digest, late.handle, x.digest, vault⟩], none⟩
    verdict proposed d p = .landed ∧ read proposed (step proposed d p) [] p.row = .forged := by
  decide

/-- A relayed copy of another account's grant is refused once that grant is reaped. -/
theorem relayed :
    verdict proposed (remove base 1) ⟨.device bob, ⟨3, vault, x.id⟩, [grantX], none⟩ = .moved := by
  decide

theorem unheld_key : offer false x other 51 = .error .unheld := rfl

/-- The removed member's own file, under the record the deployment refused. -/
def stranded : Push :=
  ⟨.device bob, ⟨2, vault, z.id⟩, [⟨z.id, vault, z.digest, late.handle, z.digest, vault⟩], none⟩

/-- Today it lands: a member a link brought the record opens it, one with no link does not. -/
theorem stranded_today :
    verdict today base stranded = .landed ∧
    read today (step today base stranded) [late] stranded.row = .opened 666 ∧
    read today (step today base stranded) [] stranded.row = .unheld := by decide

theorem stranded_refused : verdict proposed base stranded = .moved := by decide

/-- Not closed here: his own record filed before his removal is still one of his account's
(`docs/spec/sync/keys.yaml`, Sender), as for a sealed value. -/
theorem early_lands :
    verdict proposed { base with records := late :: base.records } stranded = .landed := by decide

def move (carried : List Grant) : Push := ⟨.device alice, ⟨1, other, x.id⟩, carried, none⟩
def grantOther : Grant := ⟨x.id, other, x.digest, aliceElsewhere.handle, x.digest, other⟩

/-- Today a moved row's file stays sealed to the vault it left. -/
theorem moved_today :
    verdict today base (move []) = .landed ∧
    read today (step today base (move [])) [] ⟨1, other, x.id⟩ = .unheld := by decide

/-- A move carrying its grant opens in the new vault, and the old vault's grant is reaped. -/
theorem moved_opens :
    let after := step proposed base (move [grantOther])
    read proposed after [] ⟨1, other, x.id⟩ = .opened 1 ∧
    after.grants = [grantOther] := by decide

/-- The row's file replaced while its mover was offline: the move carries no grant of the new
file, and is refused as a sealed value's is. -/
theorem replaced_moved :
    verdict proposed base { move [grantOther] with row := ⟨1, other, z.id⟩ } = .moved := by decide

/-- A write relying on a stored grant is refused once the grant is reaped under it, and the same
write carrying its grant lands. -/
theorem reaped_relied :
    let gone := remove base 1
    let write (carried : List Grant) : Push := ⟨.device alice, ⟨3, vault, x.id⟩, carried, none⟩
    gone.grants = [] ∧
    verdict proposed gone (write []) = .moved ∧
    verdict proposed gone (write [grantX]) = .landed := by decide

/-- A handler no device ran moves a row only where the vault already holds the file's grant. -/
theorem deviceless :
    verdict proposed base ⟨.deployment, ⟨1, other, x.id⟩, [], none⟩ = .unheld ∧
    verdict proposed base ⟨.deployment, ⟨4, vault, x.id⟩, [], none⟩ = .landed := by decide

/-! ## The laws -/

/-- Every row names a file its vault holds a grant of, every grant's record is filed or its
vault was rooted by a push the deployment took, and every record's signature verified. -/
def Sound (rooted : List Nat) (d : Deployment) : Prop :=
  (∀ r ∈ d.records, r.valid = true) ∧
  (∀ r ∈ d.rows, ∃ g ∈ d.grants, g.of r.file r.vault = true) ∧
  (∀ g ∈ d.grants, d.filed g = true ∨ g.vault ∈ rooted)

theorem of_find {l : List Grant} {q : Grant → Bool} {g : Grant} (h : l.find? q = some g) :
    g ∈ l ∧ q g = true := ⟨List.mem_of_find?_eq_some h, List.find?_some h⟩

theorem admitted_filed {s : Design} {d : Deployment} {p : Push} {g : Grant}
    (valid : ∀ r ∈ d.records, r.valid = true) (h : admits s d p g = true) :
    d.filed g = true ∨ p.rooted = some g.vault := by
  simp only [admits, Bool.and_eq_true, Bool.or_eq_true, beq_iff_eq] at h
  rcases h.2 with rooted | held
  · exact .inr rooted
  · left
    simp only [Deployment.filed, List.any_eq_true, Bool.and_eq_true] at held ⊢
    obtain ⟨r, mem, ⟨v, k⟩, _⟩ := held
    exact ⟨r, mem, ⟨v, k⟩, valid r mem⟩

theorem landed {rooted : List Nat} {d : Deployment} (h : Sound rooted d) (p : Push) :
    Sound (p.rooted.toList ++ rooted) (step proposed d p) := by
  obtain ⟨valid, rows, grants⟩ := h
  have weaker : ∀ g ∈ d.grants, d.filed g = true ∨ g.vault ∈ p.rooted.toList ++ rooted :=
    fun g m => (grants g m).imp id (List.mem_append_right _)
  unfold step
  split
  case isFalse => exact ⟨valid, rows, weaker⟩
  case isTrue lands =>
    cases found : chosen proposed d p with
    | none =>
      exfalso
      unfold verdict at lands
      rw [found] at lands
      cases author : p.author <;> simp [proposed, author] at lands
    | some g =>
      have names : g.of p.row.file p.row.vault = true := by
        unfold chosen at found
        split at found
        · next stored => cases found; exact (of_find stored).2
        · have := (of_find found).2; simp only [Bool.and_eq_true] at this; exact this.1
      have filed : d.filed g = true ∨ g.vault ∈ p.rooted.toList ++ rooted := by
        unfold chosen at found
        split at found
        · next stored => cases found; exact weaker g (of_find stored).1
        · have := (of_find found).2
          simp only [proposed, Bool.and_eq_true, Bool.not_true, Bool.false_or] at this
          rcases admitted_filed valid this.2 with f | r
          · exact .inl f
          · exact .inr (List.mem_append_left _ (by simp [r]))
      refine ⟨valid, ?_, ?_⟩
      · intro r mem
        have named : ∀ k : Grant, k.of r.file r.vault = true →
            Deployment.names (p.row :: d.rows.filter (·.id != p.row.id)) k = true :=
          fun k o => List.any_eq_true.mpr ⟨r, mem, o⟩
        rcases List.mem_cons.mp mem with rfl | kept
        · exact ⟨g, List.mem_filter.mpr ⟨List.mem_cons_self, named g names⟩, names⟩
        · obtain ⟨k, held, o⟩ := rows r (List.mem_filter.mp kept).1
          refine ⟨k, List.mem_filter.mpr ⟨?_, named k o⟩, o⟩
          by_cases same : k = g
          · exact same ▸ List.mem_cons_self
          · exact List.mem_cons_of_mem _ (List.mem_filter.mpr ⟨held, by simp [same]⟩)
      · intro k mem
        rcases List.mem_cons.mp (List.mem_filter.mp mem).1 with rfl | kept
        · exact filed
        · exact weaker k (List.mem_filter.mp kept).1

/-- Two members read one row alike once its grant's record is filed, whatever each one's links
brought. -/
theorem agree (s : Design) (d : Deployment) (row : Row) (g : Grant)
    (held : d.granted row.file row.vault = some g) (filed : d.filed g = true)
    (mine yours : List Rec) : read s d mine row = read s d yours row := by
  have known : ∀ link : List Rec, (d.records ++ link).any
      (fun r => r.vault == g.vault && r.handle == g.handle && r.valid) = true := by
    intro link
    simp only [Deployment.filed] at filed
    rw [List.any_append, filed, Bool.true_or]
  unfold read
  rw [held]
  cases d.files.find? (·.id == row.file) with
  | none => rfl
  | some f => simp only [known]

/-- Filing keeps every record's signature verified. -/
theorem file_sound {rooted : List Nat} {d : Deployment} (h : Sound rooted d) (user : Nat)
    (r : Rec) :
    Sound rooted (file proposed d user r) := by
  unfold file
  split
  case isFalse => exact h
  case isTrue ok =>
    simp only [proposed, Bool.not_true, Bool.false_or, Bool.and_eq_true] at ok
    refine ⟨?_, h.2.1, fun g m => (h.2.2 g m).imp (fun f => ?_) id⟩
    · intro k mem
      rcases List.mem_cons.mp mem with rfl | kept
      · exact ok.1
      · exact h.1 k kept
    · simp only [Deployment.filed, List.any_cons] at f ⊢
      rw [f, Bool.or_true]

/-- An honest device's write lands whatever the deployment reaped or another member did first. -/
theorem carried_lands (d : Deployment) (user : Nat) (row : Row) (g : Grant) (r : Rec)
    (names : g.of row.file row.vault = true) (mem : r ∈ d.records)
    (own : r.vault = g.vault ∧ r.handle = g.handle) (current : ⟨r.signer, user⟩ ∈ d.devices)
    (carried : List Grant) (has : g ∈ carried) :
    verdict proposed d ⟨.device user, row, carried, none⟩ = .landed := by
  have ok : admits proposed d ⟨.device user, row, carried, none⟩ g = true := by
    simp only [admits, proposed, Bool.not_false, Bool.true_or, Bool.true_and, Bool.or_eq_true]
    right
    exact List.any_eq_true.mpr ⟨r, mem, by
      simp only [own.1, own.2, signs, beq_self_eq_true, Bool.true_and, Bool.not_true, Bool.false_or]
      exact List.any_eq_true.mpr ⟨_, current, by simp⟩⟩
  have some : (chosen proposed d ⟨.device user, row, carried, none⟩).isSome = true := by
    unfold chosen
    split
    · rfl
    · rw [List.find?_isSome]
      exact ⟨g, has, by simp [names, ok]⟩
  cases c : chosen proposed d ⟨.device user, row, carried, none⟩ with
  | none => simp [c] at some
  | some _ => simp [verdict, c]

/-- Comparing the stated digest refuses no hostile push: one it refuses is admitted with the
file's own digest stated, its sealed bytes unchanged. -/
theorem stated_free (s : Design) (d : Deployment) (p : Push) (g : Grant) (f : File)
    (mem : f ∈ d.files) (id : f.id = g.file)
    (h : admits { s with digest := false } d p g = true) :
    admits { s with digest := true } d p { g with stated := f.digest } = true := by
  simp only [admits, Bool.and_eq_true] at h ⊢
  refine ⟨?_, h.2⟩
  simp only [Bool.not_true, Bool.false_or]
  exact List.any_eq_true.mpr ⟨f, mem, by simp [id]⟩

/-! ## The work -/

/-- What the deployment and the device do beyond a row naming a plain file. -/
structure Work where
  ranges : Nat
  reads : Nat
  writes : Nat
  sent : Nat
  sealedBytes : Nat
deriving DecidableEq, Repr

/-- A grant's bytes below a keyring's 128th generation, whose number is a varint: one more from
there, at most four (`docs/spec/fields/sealed.yaml`, Envelope, Padded). -/
def grantBytes := 74
/-- A chunk of a sealed file, its tag included (`docs/spec/fields/sealed.yaml`, File). -/
def chunkBytes := 65552

/-- Counted by hand from the design, not run: no port exists to measure. A write naming a sealed
file: the stored grant's range; for a first grant its record's range and its signer's account and
seat, for a user of one account log; the grant inserted or its count of rows written; and the grant
its row leaves, counted down or deleted. -/
def writeWork (d : Deployment) (p : Push) : Work :=
  let stored := (d.granted p.row.file p.row.vault).isSome
  let leaves := d.rows.any fun r => r.id == p.row.id &&
    !(r.file == p.row.file && r.vault == p.row.vault)
  ⟨1 + (if stored then 0 else 3) + (if leaves then 1 else 0),
   1 + (if stored then 0 else 3) + (if leaves then 1 else 0),
   1 + (if leaves then 1 else 0),
   grantBytes, grantBytes⟩

theorem write_bounded (d : Deployment) (p : Push) :
    (writeWork d p).ranges ≤ 5 ∧ (writeWork d p).reads ≤ 5 ∧ (writeWork d p).writes ≤ 2 ∧
    (writeWork d p).sent = 74 ∧ (writeWork d p).sealedBytes = 74 := by
  unfold writeWork
  dsimp only
  refine ⟨?_, ?_, ?_, rfl, rfl⟩
  · split <;> split <;> decide
  · split <;> split <;> decide
  · split <;> decide

/-- The other design's move of a file of `n` chunks: every chunk sealed and sent again. -/
def reseal (n : Nat) : Work := ⟨1, 1, 1, n * chunkBytes, n * chunkBytes⟩

theorem reseal_grows (n : Nat) (h : 0 < n) :
    (reseal (10 * n)).sent = 10 * (reseal n).sent ∧ grantBytes < (reseal n).sent := by
  simp only [reseal, chunkBytes, grantBytes]
  omega

/-- An upload itself does nothing for its grant: the write naming the file carries it. -/
def uploadWork : Work := ⟨0, 0, 0, 0, 0⟩

/-- A page's `n` distinct sealed files: each one's grant, read and sent once, opened once. -/
def openWork (n : Nat) : Work := ⟨n, n, 0, n * grantBytes, n * grantBytes⟩

theorem open_linear (n : Nat) : (openWork (10 * n)).ranges = 10 * (openWork n).ranges ∧
    (openWork (10 * n)).sent = 10 * (openWork n).sent := by
  exact ⟨rfl, Nat.mul_assoc 10 n grantBytes⟩

end Embedded.Granted
