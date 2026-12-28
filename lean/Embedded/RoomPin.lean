import Embedded.Room

/-!
# Pins with provenance: who can bring the deployment into a room

The executable model of `docs/spec/sync/keys.yaml` (Trusted, Added, Invited, Appended, and the
re-adds of Anchored and Succeeded) as revision 4 states them, against an attacker stronger than O11's:

* the deployment holds keys of the accounts `bad` names, roots audiences under them, appends any
  entry they sign where the log admits the signer, and delivers links it writes (`phish`);
* it serves any copy of a log, rolled back to any prefix or forked there and extended apart
  (`fork`), so every theorem holds of every log a device can be served, not only the newest;
* any honest account may turn insider (`corrupt`): a colluding member, or a member whose device
  was stolen and not yet cleaned out (`RoomRemove.lean` proves the cleanup). An insider signs
  whatever its account may sign, shows any fingerprint to a camera and hands the deployment every
  invite seed it holds.

A pin carries its provenance (keys.yaml, Trusted):

* `direct`: this device's own act, a screen it scanned or the `Invited` of its own account's
  invite; `src` is whose screen or redemption it took;
* `link e`: a received invite text's inviter, usable only in the log holding that `Invite`
  (L01): it trusts that one audience for reading and sealing, and vouches for nothing;
* `via V`: met in a trusted audience through an `Add{member, via}` or an `Invited`, usable only
  where every account of `V` (the entry's signer with its `via`, or the invite's signer) is a
  member (L02).

**The insider floor** (`insider_floor`). In every reachable state, in every log copy and every
prefix of one that an honest account roots, each account the deployment holds is there because
an insider acted: a member of that same log is an insider, or is an honest account that by its
own act trusted an insider (`fooled`): scanned an insider's screen, or sent its own invite link to
an insider or to the deployment. With no insider act anywhere, no honest device trusts a room
holding a deployment account (`no_deployment_member`), and the one way an honest device trusts a
log the deployment roots is a received link naming that log (`fabricated_isolated`): L01's
residue, one room shared with whoever sent the link. A pin taken through a room never displaces
another root; only this device's own direct act does (`room_pin_never_replaces`), and each device
holds one direct root per user (`one_root`).

An account a log admitted is added again (`readd`) only by a member that vouches in that log, on
the basis the log admitted it on; with an empty basis and no such trust the floor fails
(`old_readd_escalates`). Not modelled: a successor as a log of its own, whose `Add`s the deployment
serves one prefix at a time and none of which this model can tie to the `Key` they are read with,
and the re-add of a log's creator, whom the log admits on no basis.

Accounts, log copies and invite keys are numbers; `name` is the user an account root's log names,
which the deployment chooses for its own roots.
-/

namespace Embedded
namespace RoomPin

/-- Where a pin came from (keys.yaml, Trusted). -/
inductive Prov where
  | direct (src : Nat)
  | link (e : Nat)
  | via (V : List Nat)
deriving DecidableEq, Repr

def Prov.strong : Prov → Bool
  | .link _ => false
  | _ => true

/-- The `via` an `Add` signed under this pin records: the introducers it rests on. -/
def Prov.basis : Prov → List Nat
  | .via V => V
  | _ => []

structure Pin where
  root : Nat
  prov : Prov
deriving DecidableEq, Repr

/-- An audience log entry as every member device verifies it (keys.yaml, Keyring): its root, an
`Add{member, via}`, an `Invite{key}` and the joiner's own `Invited` (L03: signed by the joiner). -/
inductive En where
  | root (a : Nat)
  | add (s x : Nat) (via : List Nat)
  | invite (s e : Nat)
  | invited (x e : Nat)
deriving DecidableEq, Repr

def En.signer : En → Nat
  | .root a => a
  | .add s _ _ => s
  | .invite s _ => s
  | .invited x _ => x

def En.subject : En → Option Nat
  | .root a => some a
  | .add _ x _ => some x
  | .invite _ _ => none
  | .invited x _ => some x

def En.key : En → Option Nat
  | .invite _ e => some e
  | .invited _ e => some e
  | _ => none

/-- An entry that vouches for its audience: an `Invited` is the joiner's own, and vouches for
nothing (keys.yaml, Trusted). -/
def En.vouches : En → Bool
  | .invited _ _ => false
  | _ => true

def members (L : List En) : List Nat := L.filterMap En.subject

/-- Where a pin of `r` may be used: a direct pin anywhere, a scoped one in the log holding its
`Invite`, a `via` one where its basis are all members. -/
def Fits (L : List En) (r : Nat) : Prov → Prop
  | .direct _ => True
  | .link e => En.invite r e ∈ L
  | .via V => ∀ v ∈ V, v ∈ members L

/-- A device trusts a log for reading and sealing once an entry vouching for it is signed by a
root it may use there. -/
def trusts (pins : List Pin) (L : List En) : Prop :=
  ∃ en ∈ L, en.vouches = true ∧ ∃ p ∈ pins, p.root = en.signer ∧ Fits L p.root p.prov

/-- A device vouches in a log (adds, invites, pins its members) only once the trusting pin is
not a received link's (L01). -/
def vouched (pins : List Pin) (L : List En) : Prop :=
  ∃ en ∈ L, en.vouches = true ∧ ∃ p ∈ pins, p.root = en.signer ∧ p.prov.strong = true ∧
    Fits L p.root p.prov

structure St where
  /-- Every copy of every log the deployment can serve. -/
  log : Nat → List En
  pins : Nat → List Pin
  /-- Insiders: colluding accounts, and accounts with a stolen device not yet cleaned out. -/
  ins : List Nat
  /-- Honest accounts that by their own act trusted an insider. -/
  fooled : List Nat
  /-- Links on channels: (inviter, invite key, holder). -/
  links : List (Nat × Nat × Nat)
  /-- Invites honest members minted: (minter, key, the person it was shared to). -/
  mints : List (Nat × Nat × Nat)
  /-- Invite keys any entry or link has named. -/
  used : List Nat

def upd {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α := fun k' => if k' = k then v else f k'

theorem upd_same {α : Type} (f : Nat → α) (k : Nat) (v : α) : upd f k v k = v := by simp [upd]

theorem upd_other {α : Type} (f : Nat → α) {k k' : Nat} (v : α) (h : k' ≠ k) :
    upd f k v k' = f k' := by
  simp [upd, h]

theorem mem_upd {α : Type} {f : Nat → List α} {k k' : Nat} {v : List α} {x : α}
    (h : x ∈ upd f k v k') : (k' = k ∧ x ∈ v) ∨ x ∈ f k' := by
  by_cases hk : k' = k
  · subst hk; rw [upd_same] at h; exact Or.inl ⟨rfl, h⟩
  · rw [upd_other _ _ hk] at h; exact Or.inr h

def init : St := ⟨fun _ => [], fun a => [⟨a, .direct a⟩], [], [], [], [], []⟩

variable (bad : Nat → Bool) (name : Nat → Nat)

/-- Pins this device keeps when it takes a direct pin of `p.root`: every other root of that user
leaves (L04: only a direct pin replaces). -/
def replace (l : List Pin) (p : Pin) : List Pin := p :: l.filter (fun q => name q.root != name p.root)

/-- Whether the deployment holds invite `e`'s seed: it minted the key itself, or an honest link
went to an insider or to the deployment, or its minter turned insider. -/
def leaked (s : St) (e : Nat) : Prop :=
  (∀ i h, (i, e, h) ∉ s.mints) ∨ ∃ i h, (i, e, h) ∈ s.mints ∧ (h ∈ s.ins ∨ bad h = true ∨ i ∈ s.ins)

/-- The honest minters of the links insider `c` holds. -/
def heldBy (s : St) (c : Nat) : List Nat :=
  s.mints.filterMap fun m => if m.2.2 = c ∧ bad m.1 = false then some m.1 else none

/-- The basis `L` admitted `x` on: its `Add`'s signer and `via`, or the invite's signer for its
`Invited`. -/
def Admits (L : List En) (x : Nat) (V : List Nat) : Prop :=
  (∃ s V0, En.add s x V0 ∈ L ∧ V = s :: V0) ∨
    ∃ e i, En.invited x e ∈ L ∧ En.invite i e ∈ L ∧ V = [i]

/-- One step: an honest device's act, an insider's or the deployment's. -/
inductive Step : St → St → Prop where
  | create (s : St) (c a : Nat) (ha : bad a = false) (hi : a ∉ s.ins) (he : s.log c = []) :
      Step s { s with log := upd s.log c [.root a] }
  | forge (s : St) (c b : Nat) (hb : bad b = true) (he : s.log c = []) :
      Step s { s with log := upd s.log c [.root b] }
  /-- Rollback and equivocation: a copy of a log cut at any prefix, extended apart from then. -/
  | fork (s : St) (c c' k : Nat) (he : s.log c' = []) :
      Step s { s with log := upd s.log c' ((s.log c).take k) }
  /-- An `Add` the deployment's or an insider's key signs, where the log admits its signer. -/
  | inject (s : St) (c s0 x : Nat) (V : List Nat) (hb : bad s0 = true ∨ s0 ∈ s.ins)
      (hm : s0 ∈ members (s.log c)) :
      Step s { s with log := upd s.log c (s.log c ++ [.add s0 x V]) }
  | injectInvite (s : St) (c s0 e : Nat) (hb : bad s0 = true ∨ s0 ∈ s.ins)
      (hm : s0 ∈ members (s.log c)) :
      Step s { s with log := upd s.log c (s.log c ++ [.invite s0 e]), used := e :: s.used }
  /-- A join by an account the attacker holds, on an invite whose seed it holds. -/
  | joinBad (s : St) (c x i e : Nat) (hb : bad x = true ∨ x ∈ s.ins) (hl : leaked bad s e)
      (hi : En.invite i e ∈ s.log c) (him : i ∈ members (s.log c)) :
      Step s { s with log := upd s.log c (s.log c ++ [.invited x e]) }
  | corrupt (s : St) (c : Nat) (hc : bad c = false) :
      Step s { s with ins := c :: s.ins, fooled := heldBy bad s c ++ s.fooled }
  /-- A camera reads a root off presenter `p`'s screen: its own, or any an insider shows. -/
  | scan (s : St) (a p r : Nat) (ha : bad a = false) (hai : a ∉ s.ins)
      (hr : (bad p = false ∧ p ∉ s.ins ∧ r = p) ∨ p ∈ s.ins) :
      Step s { s with
        pins := upd s.pins a (replace name (s.pins a) ⟨r, .direct p⟩),
        fooled := (if p ∈ s.ins then a :: s.fooled else s.fooled) }
  /-- An honest member mints an invite and shares its link with `h`, by the share sheet. -/
  | mint (s : St) (c m e h : Nat) (hm : bad m = false) (hmi : m ∉ s.ins)
      (hmem : m ∈ members (s.log c)) (ht : vouched (s.pins m) (s.log c)) (hu : e ∉ s.used) :
      Step s { s with
        log := upd s.log c (s.log c ++ [.invite m e]), used := e :: s.used,
        links := (m, e, h) :: s.links, mints := (m, e, h) :: s.mints,
        fooled := (if h ∈ s.ins ∨ bad h = true then m :: s.fooled else s.fooled) }
  /-- The deployment writes a link of its own onto an honest user's channel. -/
  | phish (s : St) (b e j : Nat) (hb : bad b = true) :
      Step s { s with links := (b, e, j) :: s.links, used := e :: s.used }
  /-- An honest user unlocks a link it received: a scoped pin, refused when it names a user the
  device pins another root of (L01). -/
  | redeem (s : St) (j i e : Nat) (hj : bad j = false) (hji : j ∉ s.ins) (hl : (i, e, j) ∈ s.links)
      (hone : ∀ p ∈ s.pins j, name p.root = name i → p.root = i) :
      Step s { s with pins := upd s.pins j (⟨i, .link e⟩ :: s.pins j) }
  /-- The joiner appends its own `Invited` (L03). -/
  | joinSelf (s : St) (c j i e : Nat) (hj : bad j = false) (hji : j ∉ s.ins)
      (hl : (i, e, j) ∈ s.links) (hi : En.invite i e ∈ s.log c) (ht : trusts (s.pins j) (s.log c)) :
      Step s { s with log := upd s.log c (s.log c ++ [.invited j e]) }
  /-- The inviter's device pins the account an `Invited` of its own invite names. -/
  | admit (s : St) (c m e h x : Nat) (hm : bad m = false) (hmi : m ∉ s.ins)
      (hmint : (m, e, h) ∈ s.mints) (hi : En.invited x e ∈ s.log c) :
      Step s { s with pins := upd s.pins m (replace name (s.pins m) ⟨x, .direct h⟩) }
  /-- A member adds a root under a pin that fits this log, recording its basis as `via`. -/
  | addName (s : St) (c m : Nat) (p : Pin) (hm : bad m = false) (hmi : m ∉ s.ins)
      (hmem : m ∈ members (s.log c)) (ht : vouched (s.pins m) (s.log c)) (hp : p ∈ s.pins m)
      (hs : p.prov.strong = true) (hf : Fits (s.log c) p.root p.prov) :
      Step s { s with log := upd s.log c (s.log c ++ [.add m p.root p.prov.basis]) }
  /-- A member adds again an account the log admitted, naming the basis it was admitted on. -/
  | readd (s : St) (c m x : Nat) (V : List Nat) (hm : bad m = false) (hmi : m ∉ s.ins)
      (hmem : m ∈ members (s.log c)) (ht : vouched (s.pins m) (s.log c))
      (had : Admits (s.log c) x V) :
      Step s { s with log := upd s.log c (s.log c ++ [.add m x V]) }
  /-- A device meets an added member of a log it vouches in: basis the signer and its `via`. -/
  | meetAdd (s : St) (c a s0 x : Nat) (V : List Nat) (ha : bad a = false) (hai : a ∉ s.ins)
      (ht : vouched (s.pins a) (s.log c)) (hen : En.add s0 x V ∈ s.log c) :
      Step s { s with pins := upd s.pins a (⟨x, .via (s0 :: V)⟩ :: s.pins a) }
  /-- A device meets a joiner: basis the invite's signer, its admitter (L03). -/
  | meetJoin (s : St) (c a i x e : Nat) (ha : bad a = false) (hai : a ∉ s.ins)
      (ht : vouched (s.pins a) (s.log c)) (hj : En.invited x e ∈ s.log c)
      (hi : En.invite i e ∈ s.log c) :
      Step s { s with pins := upd s.pins a (⟨x, .via [i]⟩ :: s.pins a) }

inductive Reach : St → Prop where
  | init : Reach init
  | step {s t : St} : Reach s → Step bad name s t → Reach t

/-- An honest account roots the log. -/
def HR (L : List En) : Prop := ∃ a, L.head? = some (.root a) ∧ bad a = false

/-- Some insider act has happened. -/
def Acted (s : St) : Prop := ∃ w, w ∈ s.ins ∨ w ∈ s.fooled

/-- The floor for one log: a deployment account in it has an insider beside it, or an honest
member that trusted an insider by its own act. -/
def Wit (s : St) (P : List En) : Prop :=
  HR bad P → ∀ x ∈ members P, bad x = true → ∃ w ∈ members P, w ∈ s.ins ∨ w ∈ s.fooled

def Tainted (s : St) (c : Nat) : Prop := c ∈ s.ins ∨ c ∈ s.fooled ∨ bad c = true

/-- What a deployment root pinned by an honest device rests on. -/
def PinOk (s : St) (a : Nat) : Prov → Prop
  | .direct _ => a ∈ s.fooled
  | .link _ => True
  | .via V => ∃ v ∈ V, Tainted bad s v

/-! ## Lemmas on logs -/

theorem mem_members {L : List En} {x : Nat} : x ∈ members L ↔ ∃ en ∈ L, en.subject = some x := by
  simp [members]

theorem members_snoc {L : List En} {en : En} {x : Nat} :
    x ∈ members (L ++ [en]) ↔ x ∈ members L ∨ en.subject = some x := by
  simp only [mem_members, List.mem_append, List.mem_singleton]
  constructor
  · rintro ⟨e, he | rfl, hs⟩
    · exact Or.inl ⟨e, he, hs⟩
    · exact Or.inr hs
  · rintro (⟨e, he, hs⟩ | hs)
    · exact ⟨e, Or.inl he, hs⟩
    · exact ⟨en, Or.inr rfl, hs⟩

theorem members_prefix {L M : List En} (h : L <+: M) {x : Nat} (hx : x ∈ members L) :
    x ∈ members M := by
  rw [mem_members] at hx ⊢
  obtain ⟨en, hen, hs⟩ := hx
  exact ⟨en, h.subset hen, hs⟩

theorem ne_nil_of_member {L : List En} {x : Nat} (h : x ∈ members L) : L ≠ [] := by
  intro hn; subst hn; simp [members] at h

theorem head_snoc {L : List En} (h : L ≠ []) (en : En) : (L ++ [en]).head? = L.head? := by
  cases L with
  | nil => exact absurd rfl h
  | cons y ys => rfl

theorem hr_snoc {L : List En} (h : L ≠ []) (en : En) : HR bad (L ++ [en]) ↔ HR bad L := by
  simp [HR, head_snoc h]

theorem hr_of_prefix {L M : List En} (h : L <+: M) (hne : L ≠ []) (hr : HR bad L) : HR bad M := by
  obtain ⟨t, rfl⟩ := h
  obtain ⟨a, ha, hb⟩ := hr
  refine ⟨a, ?_, hb⟩
  cases L with
  | nil => exact absurd rfl hne
  | cons y ys => simpa using ha

theorem prefix_head_eq {L M : List En} (h : L <+: M) {y : En} (hy : L.head? = some y) :
    M.head? = some y := by
  obtain ⟨t, rfl⟩ := h
  cases L with
  | nil => simp at hy
  | cons z zs => simpa using hy

/-! ## The invariants, layer by layer -/

theorem reach_fooled_clean {s : St} (h : Reach bad name s) : ∀ c ∈ s.fooled, bad c = false := by
  induction h with
  | init => simp [init]
  | step _ hs ih =>
    cases hs with
    | corrupt c hc =>
      intro w hw
      rcases List.mem_append.mp hw with hw | hw
      · simp only [heldBy, List.mem_filterMap] at hw
        obtain ⟨m, _, hm⟩ := hw
        split at hm
        · rename_i hh; cases hm; exact hh.2
        · cases hm
      · exact ih w hw
    | scan a p r ha _ _ =>
      intro w hw; dsimp only at hw
      split at hw
      · rcases List.mem_cons.mp hw with rfl | hw
        · exact ha
        · exact ih w hw
      · exact ih w hw
    | mint c m e h hm _ _ _ _ =>
      intro w hw; dsimp only at hw
      split at hw
      · rcases List.mem_cons.mp hw with rfl | hw
        · exact hm
        · exact ih w hw
      · exact ih w hw
    | _ => exact ih

/-- Every key an entry names is used, and so is every minted key. -/
structure Used (s : St) : Prop where
  entries : ∀ c en e, en ∈ s.log c → en.key = some e → e ∈ s.used
  mints : ∀ i e h, (i, e, h) ∈ s.mints → e ∈ s.used

theorem reach_used {s : St} (h : Reach bad name s) : Used s := by
  induction h with
  | init => exact ⟨fun _ _ _ h => by simp [init] at h, fun _ _ _ h => by simp [init] at h⟩
  | step _ hs ih =>
    cases hs with
    | create c a _ _ _ =>
      refine ⟨fun c' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · simp at hen; subst hen; simp [En.key] at hk
      · exact ih.entries c' en e hen hk
    | forge c b _ _ =>
      refine ⟨fun c' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · simp at hen; subst hen; simp [En.key] at hk
      · exact ih.entries c' en e hen hk
    | fork c c' k _ =>
      refine ⟨fun c'' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · exact ih.entries c en e (List.mem_of_mem_take hen) hk
      · exact ih.entries c'' en e hen hk
    | inject c s0 x V _ _ =>
      refine ⟨fun c' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih.entries _ en e hen hk
        · simp at hen; subst hen; simp [En.key] at hk
      · exact ih.entries c' en e hen hk
    | injectInvite c s0 e0 _ _ =>
      refine ⟨fun c' en e hen hk => ?_, fun i e h hm => List.mem_cons_of_mem _ (ih.mints i e h hm)⟩
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact List.mem_cons_of_mem _ (ih.entries _ en e hen hk)
        · simp at hen; subst hen; simp [En.key] at hk; subst hk; exact List.mem_cons_self
      · exact List.mem_cons_of_mem _ (ih.entries c' en e hen hk)
    | joinBad c x i e0 _ _ hi _ =>
      refine ⟨fun c' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih.entries _ en e hen hk
        · simp at hen; subst hen; simp [En.key] at hk; subst hk
          exact ih.entries _ _ _ hi rfl
      · exact ih.entries c' en e hen hk
    | mint c m e0 h _ _ _ _ _ =>
      refine ⟨fun c' en e hen hk => ?_, fun i e h' hm => ?_⟩
      · rcases mem_upd hen with ⟨rfl, hen⟩ | hen
        · rcases List.mem_append.mp hen with hen | hen
          · exact List.mem_cons_of_mem _ (ih.entries _ en e hen hk)
          · simp at hen; subst hen; simp [En.key] at hk; subst hk; exact List.mem_cons_self
        · exact List.mem_cons_of_mem _ (ih.entries c' en e hen hk)
      · rcases List.mem_cons.mp hm with hm | hm
        · simp at hm; obtain ⟨_, rfl, _⟩ := hm; exact List.mem_cons_self
        · exact List.mem_cons_of_mem _ (ih.mints i e h' hm)
    | phish b e0 j _ =>
      exact ⟨fun c en e hen hk => List.mem_cons_of_mem _ (ih.entries c en e hen hk),
        fun i e h hm => List.mem_cons_of_mem _ (ih.mints i e h hm)⟩
    | joinSelf c j i e0 _ _ _ hi _ =>
      refine ⟨fun c' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih.entries _ en e hen hk
        · simp at hen; subst hen; simp [En.key] at hk; subst hk
          exact ih.entries _ _ _ hi rfl
      · exact ih.entries c' en e hen hk
    | addName c m p _ _ _ _ _ _ _ =>
      refine ⟨fun c' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih.entries _ en e hen hk
        · simp at hen; subst hen; simp [En.key] at hk
      · exact ih.entries c' en e hen hk
    | readd c m x V _ _ _ _ _ =>
      refine ⟨fun c' en e hen hk => ?_, ih.mints⟩
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih.entries _ en e hen hk
        · simp at hen; subst hen; simp [En.key] at hk
      · exact ih.entries c' en e hen hk
    | _ => exact ⟨ih.entries, ih.mints⟩

/-- Minted keys are unique: one minter and one holder a key. -/
theorem reach_unique {s : St} (h : Reach bad name s) :
    ∀ i e h i' h', (i, e, h) ∈ s.mints → (i', e, h') ∈ s.mints → i = i' ∧ h = h' := by
  induction h with
  | init => simp [init]
  | @step s t hr hs ih =>
    have hu := reach_used bad name hr
    cases hs with
    | mint c m e0 h0 _ _ _ _ hfresh =>
      intro i e h i' h' h1 h2
      simp only [List.mem_cons, Prod.mk.injEq] at h1 h2
      rcases h1 with ⟨rfl, rfl, rfl⟩ | h1 <;> rcases h2 with ⟨rfl, he, rfl⟩ | h2
      · exact ⟨rfl, rfl⟩
      · exact absurd (hu.mints _ _ _ h2) hfresh
      · subst he; exact absurd (hu.mints _ _ _ h1) hfresh
      · exact ih i e h i' h' h1 h2
    | _ => exact ih

/-- An `Invite` an honest account signs is one of its mints. -/
theorem reach_invites {s : St} (h : Reach bad name s) :
    ∀ c i e, En.invite i e ∈ s.log c → bad i = false → i ∉ s.ins → ∃ h, (i, e, h) ∈ s.mints := by
  induction h with
  | init => simp [init]
  | step _ hs ih =>
    cases hs with
    | create c a _ _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · simp at hen
      · exact ih c' i e hen hb hi
    | forge c b _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · simp at hen
      · exact ih c' i e hen hb hi
    | fork c c' k _ =>
      intro c'' i e hen hb hi
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · exact ih c i e (List.mem_of_mem_take hen) hb hi
      · exact ih c'' i e hen hb hi
    | inject c s0 x V _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ i e hen hb hi
        · simp at hen
      · exact ih c' i e hen hb hi
    | injectInvite c s0 e0 hb0 _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ i e hen hb hi
        · simp at hen; obtain ⟨rfl, rfl⟩ := hen
          rcases hb0 with h | h
          · rw [hb] at h; cases h
          · exact absurd h hi
      · exact ih c' i e hen hb hi
    | joinBad c x i0 e0 _ _ _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ i e hen hb hi
        · simp at hen
      · exact ih c' i e hen hb hi
    | corrupt c _ =>
      intro c' i e hen hb hi
      exact ih c' i e hen hb (fun h => hi (List.mem_cons_of_mem _ h))
    | mint c m e0 h0 _ _ _ _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · obtain ⟨h, hh⟩ := ih _ i e hen hb hi; exact ⟨h, List.mem_cons_of_mem _ hh⟩
        · simp at hen; obtain ⟨rfl, rfl⟩ := hen; exact ⟨h0, List.mem_cons_self⟩
      · obtain ⟨h, hh⟩ := ih c' i e hen hb hi; exact ⟨h, List.mem_cons_of_mem _ hh⟩
    | joinSelf c j i0 e0 _ _ _ _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ i e hen hb hi
        · simp at hen
      · exact ih c' i e hen hb hi
    | addName c m p _ _ _ _ _ _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ i e hen hb hi
        · simp at hen
      · exact ih c' i e hen hb hi
    | readd c m x V _ _ _ _ _ =>
      intro c' i e hen hb hi
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ i e hen hb hi
        · simp at hen
      · exact ih c' i e hen hb hi
    | _ => exact ih

/-- A link an honest minter shared with an insider or with the deployment fooled its minter. -/
theorem reach_shared {s : St} (h : Reach bad name s) :
    ∀ i e h, (i, e, h) ∈ s.mints → (h ∈ s.ins ∨ bad h = true) → bad i = false →
      i ∈ s.ins ∨ i ∈ s.fooled := by
  induction h with
  | init => simp [init]
  | step _ hs ih =>
    cases hs with
    | corrupt c hc =>
      intro i e h hm hh hb
      simp only [List.mem_cons] at hh
      rcases hh with (rfl | hh) | hh
      · right
        refine List.mem_append_left _ ?_
        simp only [heldBy, List.mem_filterMap]
        exact ⟨(i, e, h), hm, by simp [hb]⟩
      · rcases ih i e h hm (Or.inl hh) hb with h1 | h1
        · exact Or.inl (List.mem_cons_of_mem _ h1)
        · exact Or.inr (List.mem_append_right _ h1)
      · rcases ih i e h hm (Or.inr hh) hb with h1 | h1
        · exact Or.inl (List.mem_cons_of_mem _ h1)
        · exact Or.inr (List.mem_append_right _ h1)
    | scan a p r _ _ _ =>
      intro i e h hm hh hb
      rcases ih i e h hm hh hb with h1 | h1
      · exact Or.inl h1
      · right; dsimp only; split
        · exact List.mem_cons_of_mem _ h1
        · exact h1
    | mint c m e0 h0 _ _ _ _ _ =>
      intro i e h hm hh hb
      dsimp only at hm hh ⊢
      rcases List.mem_cons.mp hm with hm | hm
      · simp at hm; obtain ⟨rfl, rfl, rfl⟩ := hm
        right; split
        · exact List.mem_cons_self
        · rename_i hn; exact absurd hh hn
      · rcases ih i e h hm hh hb with h1 | h1
        · exact Or.inl h1
        · right; split
          · exact List.mem_cons_of_mem _ h1
          · exact h1
    | _ => exact ih

/-- A deployment account's `Invited` rides an invite whose seed the deployment holds. -/
theorem reach_joins {s : St} (h : Reach bad name s) :
    ∀ c x e, En.invited x e ∈ s.log c → bad x = true → leaked bad s e := by
  induction h with
  | init => simp [init]
  | @step s t hr hs ih =>
    have hu := reach_used bad name hr
    cases hs with
    | create c a _ _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · simp at hen
      · exact ih c' x e hen hb
    | forge c b _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · simp at hen
      · exact ih c' x e hen hb
    | fork c c' k _ =>
      intro c'' x e hen hb
      rcases mem_upd hen with ⟨_, hen⟩ | hen
      · exact ih c x e (List.mem_of_mem_take hen) hb
      · exact ih c'' x e hen hb
    | inject c s0 x0 V _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ x e hen hb
        · simp at hen
      · exact ih c' x e hen hb
    | injectInvite c s0 e0 _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ x e hen hb
        · simp at hen
      · exact ih c' x e hen hb
    | joinBad c x0 i e0 _ hl _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ x e hen hb
        · simp at hen; obtain ⟨rfl, rfl⟩ := hen; exact hl
      · exact ih c' x e hen hb
    | corrupt c _ =>
      intro c' x e hen hb
      rcases ih c' x e hen hb with h1 | ⟨i, h, hm, hh⟩
      · exact Or.inl h1
      · refine Or.inr ⟨i, h, hm, ?_⟩
        rcases hh with hh | hh | hh
        · exact Or.inl (List.mem_cons_of_mem _ hh)
        · exact Or.inr (Or.inl hh)
        · exact Or.inr (Or.inr (List.mem_cons_of_mem _ hh))
    | mint c m e0 h0 _ _ _ _ hfresh =>
      intro c' x e hen hb
      have hne : En.invited x e ∈ s.log c' → e ≠ e0 :=
        fun h he => hfresh (he ▸ hu.entries _ _ e h rfl)
      have hlk : En.invited x e ∈ s.log c' → leaked bad
          { s with
            log := upd s.log c (s.log c ++ [.invite m e0]), used := e0 :: s.used,
            links := (m, e0, h0) :: s.links, mints := (m, e0, h0) :: s.mints,
            fooled := (if h0 ∈ s.ins ∨ bad h0 = true then m :: s.fooled else s.fooled) } e := by
        intro h
        rcases ih c' x e h hb with h1 | ⟨i, h', hm, hh⟩
        · refine Or.inl (fun i h' hm => ?_)
          rcases List.mem_cons.mp hm with hm | hm
          · simp at hm; exact hne h hm.2.1
          · exact h1 i h' hm
        · exact Or.inr ⟨i, h', List.mem_cons_of_mem _ hm, hh⟩
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact hlk hen
        · simp at hen
      · exact hlk hen
    | joinSelf c j i e0 hj _ _ _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ x e hen hb
        · simp at hen; obtain ⟨rfl, rfl⟩ := hen; rw [hj] at hb; cases hb
      · exact ih c' x e hen hb
    | addName c m p _ _ _ _ _ _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ x e hen hb
        · simp at hen
      · exact ih c' x e hen hb
    | readd c m x0 V _ _ _ _ _ =>
      intro c' x e hen hb
      rcases mem_upd hen with ⟨rfl, hen⟩ | hen
      · rcases List.mem_append.mp hen with hen | hen
        · exact ih _ x e hen hb
        · simp at hen
      · exact ih c' x e hen hb
    | _ => exact ih

theorem reach_ins_clean {s : St} (h : Reach bad name s) : ∀ c ∈ s.ins, bad c = false := by
  induction h with
  | init => simp [init]
  | step _ hs ih =>
    cases hs with
    | corrupt c hc =>
      intro w hw
      rcases List.mem_cons.mp hw with rfl | hw
      · exact hc
      · exact ih w hw
    | _ => exact ih

/-- Insiders and the fooled only grow. -/
theorem step_grows {s t : St} (h : Step bad name s t) :
    (∀ w ∈ s.ins, w ∈ t.ins) ∧ (∀ w ∈ s.fooled, w ∈ t.fooled) := by
  cases h with
  | corrupt c _ =>
    exact ⟨fun w hw => List.mem_cons_of_mem _ hw, fun w hw => List.mem_append_right _ hw⟩
  | scan a p r _ _ _ =>
    refine ⟨fun w hw => hw, fun w hw => ?_⟩
    dsimp only; split
    · exact List.mem_cons_of_mem _ hw
    · exact hw
  | mint c m e h _ _ _ _ _ =>
    refine ⟨fun w hw => hw, fun w hw => ?_⟩
    dsimp only; split
    · exact List.mem_cons_of_mem _ hw
    · exact hw
  | _ => exact ⟨fun w hw => hw, fun w hw => hw⟩

theorem tainted_mono {s t : St} {v : Nat} (h : Tainted bad s v) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) : Tainted bad t v := by
  rcases h with h | h | h
  · exact Or.inl (hi v h)
  · exact Or.inr (Or.inl (hf v h))
  · exact Or.inr (Or.inr h)

theorem pinok_mono {s t : St} {a : Nat} {pr : Prov} (h : PinOk bad s a pr)
    (hi : ∀ w ∈ s.ins, w ∈ t.ins) (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) : PinOk bad t a pr := by
  cases pr with
  | direct _ => exact hf a h
  | link _ => trivial
  | via V =>
    obtain ⟨v, hv, ht⟩ := h
    exact ⟨v, hv, tainted_mono bad ht hi hf⟩

/-- The admitter of a deployment account's `Invited` is tainted. -/
theorem leaked_tainted {s : St} (h : Reach bad name s) {e i c : Nat} (hl : leaked bad s e)
    (hi : En.invite i e ∈ s.log c) : Tainted bad s i := by
  by_cases hb : bad i = true
  · exact Or.inr (Or.inr hb)
  have hb : bad i = false := by simpa using hb
  by_cases hin : i ∈ s.ins
  · exact Or.inl hin
  obtain ⟨h0, hm⟩ := reach_invites bad name h c i e hi hb hin
  rcases hl with h1 | ⟨i', h', hm', hh⟩
  · exact absurd hm (h1 i h0)
  · obtain ⟨rfl, rfl⟩ := reach_unique bad name h i' e h' i h0 hm' hm
    rcases hh with hh | hh | hh
    · rcases reach_shared bad name h _ _ _ hm (Or.inl hh) hb with h2 | h2
      · exact Or.inl h2
      · exact Or.inr (Or.inl h2)
    · rcases reach_shared bad name h _ _ _ hm (Or.inr hh) hb with h2 | h2
      · exact Or.inl h2
      · exact Or.inr (Or.inl h2)
    · exact Or.inl hh

/-- An inviter that pins a deployment account from its own invite was fooled. -/
theorem admit_fooled {s : St} (h : Reach bad name s) {m e h0 x c : Nat} (hm : bad m = false)
    (hmi : m ∉ s.ins) (hmint : (m, e, h0) ∈ s.mints) (hi : En.invited x e ∈ s.log c)
    (hx : bad x = true) : m ∈ s.fooled := by
  rcases reach_joins bad name h c x e hi hx with h1 | ⟨i', h', hm', hh⟩
  · exact absurd hmint (h1 m h0)
  · obtain ⟨rfl, rfl⟩ := reach_unique bad name h i' e h' m h0 hm' hmint
    rcases hh with hh | hh | hh
    · rcases reach_shared bad name h _ _ _ hmint (Or.inl hh) hm with h2 | h2
      · exact absurd h2 hmi
      · exact h2
    · rcases reach_shared bad name h _ _ _ hmint (Or.inr hh) hm with h2 | h2
      · exact absurd h2 hmi
      · exact h2
    · exact absurd hh hmi

theorem admits_member {L : List En} {x : Nat} {V : List Nat} (h : Admits L x V) :
    x ∈ members L := by
  rcases h with ⟨s, V0, hen, _⟩ | ⟨e, _, hen, _, _⟩
  · exact mem_members.mpr ⟨_, hen, rfl⟩
  · exact mem_members.mpr ⟨_, hen, rfl⟩

theorem mem_replace {l : List Pin} {q p : Pin} (h : p ∈ replace name l q) : p = q ∨ p ∈ l := by
  rcases List.mem_cons.mp h with h | h
  · exact Or.inl h
  · exact Or.inr (List.mem_filter.mp h).1

/-- Pins and adds of honest devices: what each deployment root rests on. -/
structure PE (s : St) : Prop where
  pins : ∀ a, bad a = false → a ∉ s.ins → ∀ p ∈ s.pins a, bad p.root = true → PinOk bad s a p.prov
  adds : ∀ c s0 x V, En.add s0 x V ∈ s.log c → bad s0 = false → s0 ∉ s.ins → bad x = true →
    s0 ∈ s.fooled ∨ ∃ v ∈ V, Tainted bad s v

/-- Carry `PE.pins` over a step that changes no pins. -/
theorem pins_keep {s t : St} (hp : PE bad s) (he : t.pins = s.pins) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) :
    ∀ a, bad a = false → a ∉ t.ins → ∀ p ∈ t.pins a, bad p.root = true → PinOk bad t a p.prov := by
  intro a ha hai p hp' hb
  rw [he] at hp'
  exact pinok_mono bad (hp.pins a ha (fun h => hai (hi a h)) p hp' hb) hi hf

/-- Carry `PE.pins` over a step that changes one account's pins. -/
theorem pins_upd_ok {s t : St} (hp : PE bad s) {a0 : Nat} {l : List Pin}
    (he : t.pins = upd s.pins a0 l) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled)
    (hl : bad a0 = false → a0 ∉ t.ins → ∀ p ∈ l, bad p.root = true → PinOk bad t a0 p.prov) :
    ∀ a, bad a = false → a ∉ t.ins → ∀ p ∈ t.pins a, bad p.root = true → PinOk bad t a p.prov := by
  intro a ha hai p hp' hb
  rw [he] at hp'
  by_cases h : a = a0
  · subst h; rw [upd_same] at hp'; exact hl ha hai p hp' hb
  · rw [upd_other _ _ h] at hp'
    exact pinok_mono bad (hp.pins a ha (fun h => hai (hi a h)) p hp' hb) hi hf

/-- Carry `PE.adds` over a step that appends `en` to copy `c0`, or sets it to a list `L`. -/
theorem adds_set {s t : St} (hp : PE bad s) {c0 : Nat} {L : List En}
    (he : t.log = upd s.log c0 L) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled)
    (hL : ∀ s0 x V, En.add s0 x V ∈ L → bad s0 = false → s0 ∉ t.ins → bad x = true →
      s0 ∈ t.fooled ∨ ∃ v ∈ V, Tainted bad t v) :
    ∀ c s0 x V, En.add s0 x V ∈ t.log c → bad s0 = false → s0 ∉ t.ins → bad x = true →
      s0 ∈ t.fooled ∨ ∃ v ∈ V, Tainted bad t v := by
  intro c s0 x V hen hb hsi hx
  rw [he] at hen
  rcases mem_upd hen with ⟨_, hen⟩ | hen
  · exact hL s0 x V hen hb hsi hx
  · rcases hp.adds c s0 x V hen hb (fun h => hsi (hi s0 h)) hx with h1 | ⟨v, hv, ht⟩
    · exact Or.inl (hf s0 h1)
    · exact Or.inr ⟨v, hv, tainted_mono bad ht hi hf⟩

theorem adds_keep {s t : St} (hp : PE bad s) (he : t.log = s.log) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) :
    ∀ c s0 x V, En.add s0 x V ∈ t.log c → bad s0 = false → s0 ∉ t.ins → bad x = true →
      s0 ∈ t.fooled ∨ ∃ v ∈ V, Tainted bad t v := by
  intro c s0 x V hen hb hsi hx
  rw [he] at hen
  rcases hp.adds c s0 x V hen hb (fun h => hsi (hi s0 h)) hx with h1 | ⟨v, hv, ht⟩
  · exact Or.inl (hf s0 h1)
  · exact Or.inr ⟨v, hv, tainted_mono bad ht hi hf⟩

/-- The basis a log admitted a deployment account on rests on something tainted, so an `Add`
naming it adds nothing that log did not. -/
theorem admits_tainted {s : St} (h : Reach bad name s) (hp : PE bad s) {c x : Nat}
    {V : List Nat} (ha : Admits (s.log c) x V) (hx : bad x = true) : ∃ v ∈ V, Tainted bad s v := by
  rcases ha with ⟨s0, V0, hen, rfl⟩ | ⟨e, i, hen, hi, rfl⟩
  · by_cases hc : bad s0 = false ∧ s0 ∉ s.ins
    · rcases hp.adds c s0 x V0 hen hc.1 hc.2 hx with h1 | ⟨v, hv, ht⟩
      · exact ⟨s0, List.mem_cons_self, Or.inr (Or.inl h1)⟩
      · exact ⟨v, List.mem_cons_of_mem _ hv, ht⟩
    · refine ⟨s0, List.mem_cons_self, ?_⟩
      by_cases hb0 : bad s0 = true
      · exact Or.inr (Or.inr hb0)
      · exact Or.inl (by simp_all)
  · exact ⟨i, List.mem_cons_self,
      leaked_tainted bad name h (reach_joins bad name h c x e hen hx) hi⟩

theorem reach_pe {s : St} (h : Reach bad name s) : PE bad s := by
  induction h with
  | init =>
    refine ⟨fun a ha _ p hp hb => ?_, fun c s0 x V h => by simp [init] at h⟩
    simp [init] at hp; subst hp; simp at hb; rw [ha] at hb; cases hb
  | @step s t hr hs ih =>
    have hg := step_grows bad name hs
    cases hs with
    | create c a _ _ _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen; simp at hen
    | forge c b _ _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen; simp at hen
    | fork c c' k _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      exact ih.adds c s0 x V (List.mem_of_mem_take hen) hb hsi hx
    | inject c s0' x' V' hb0 _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      rcases List.mem_append.mp hen with hen | hen
      · exact ih.adds c s0 x V hen hb hsi hx
      · simp at hen; obtain ⟨rfl, rfl, rfl⟩ := hen
        rcases hb0 with h1 | h1
        · rw [hb] at h1; cases h1
        · exact absurd h1 hsi
    | injectInvite c s0' e _ _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      rcases List.mem_append.mp hen with hen | hen
      · exact ih.adds c s0 x V hen hb hsi hx
      · simp at hen
    | joinBad c x' i e _ _ _ _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      rcases List.mem_append.mp hen with hen | hen
      · exact ih.adds c s0 x V hen hb hsi hx
      · simp at hen
    | corrupt c _ =>
      exact ⟨pins_keep bad ih rfl hg.1 hg.2, adds_keep bad ih rfl hg.1 hg.2⟩
    | scan a p r _ _ hr' =>
      refine ⟨pins_upd_ok bad ih rfl hg.1 hg.2 ?_, adds_keep bad ih rfl hg.1 hg.2⟩
      intro ha hai q hq hb
      rcases mem_replace name hq with rfl | hq
      · rcases hr' with ⟨hp, _, rfl⟩ | hp
        · simp at hb; rw [hp] at hb; cases hb
        · show a ∈ (if p ∈ s.ins then a :: s.fooled else s.fooled)
          split
          · exact List.mem_cons_self
          · rename_i hn; exact absurd hp hn
      · exact pinok_mono bad (ih.pins a ha hai q hq hb) hg.1 hg.2
    | mint c m e h0 _ _ _ _ _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      rcases List.mem_append.mp hen with hen | hen
      · rcases ih.adds c s0 x V hen hb hsi hx with h1 | ⟨v, hv, ht⟩
        · exact Or.inl (hg.2 s0 h1)
        · exact Or.inr ⟨v, hv, tainted_mono bad ht hg.1 hg.2⟩
      · simp at hen
    | phish b e j _ =>
      exact ⟨pins_keep bad ih rfl hg.1 hg.2, adds_keep bad ih rfl hg.1 hg.2⟩
    | redeem j i e _ _ _ _ =>
      refine ⟨pins_upd_ok bad ih rfl hg.1 hg.2 ?_, adds_keep bad ih rfl hg.1 hg.2⟩
      intro ha hai q hq hb
      rcases List.mem_cons.mp hq with rfl | hq
      · trivial
      · exact ih.pins j ha hai q hq hb
    | joinSelf c j i e _ _ _ _ _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      rcases List.mem_append.mp hen with hen | hen
      · exact ih.adds c s0 x V hen hb hsi hx
      · simp at hen
    | admit c m e h0 x hm hmi hmint hi =>
      refine ⟨pins_upd_ok bad ih rfl hg.1 hg.2 ?_, adds_keep bad ih rfl hg.1 hg.2⟩
      intro ha hai q hq hb
      rcases mem_replace name hq with rfl | hq
      · exact admit_fooled bad name hr hm hmi hmint hi hb
      · exact ih.pins m ha hai q hq hb
    | addName c m p hm hmi _ _ hp hst _ =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      rcases List.mem_append.mp hen with hen | hen
      · exact ih.adds c s0 x V hen hb hsi hx
      · simp at hen; obtain ⟨rfl, rfl, rfl⟩ := hen
        have hok := ih.pins s0 hm hmi p hp hx
        cases hpr : p.prov with
        | direct _ => rw [hpr] at hok; exact Or.inl hok
        | link _ => rw [hpr] at hst; cases hst
        | via V' => rw [hpr] at hok; exact Or.inr (by simpa [Prov.basis, PinOk, Tainted] using hok)
    | meetAdd c a s0' x' V' ha hai _ hen' =>
      refine ⟨pins_upd_ok bad ih rfl hg.1 hg.2 ?_, adds_keep bad ih rfl hg.1 hg.2⟩
      intro _ _ q hq hb
      rcases List.mem_cons.mp hq with rfl | hq
      · show ∃ v ∈ s0' :: V', Tainted bad s v
        by_cases hc : bad s0' = false ∧ s0' ∉ s.ins
        · rcases ih.adds c s0' x' V' hen' hc.1 hc.2 hb with h1 | ⟨v, hv, ht⟩
          · exact ⟨s0', List.mem_cons_self, Or.inr (Or.inl h1)⟩
          · exact ⟨v, List.mem_cons_of_mem _ hv, ht⟩
        · refine ⟨s0', List.mem_cons_self, ?_⟩
          by_cases hb0 : bad s0' = true
          · exact Or.inr (Or.inr hb0)
          · exact Or.inl (by simp_all)
      · exact ih.pins a ha hai q hq hb
    | readd c m x' V' _ _ _ _ had =>
      refine ⟨pins_keep bad ih rfl hg.1 hg.2, adds_set bad ih rfl hg.1 hg.2 ?_⟩
      intro s0 x V hen hb hsi hx
      rcases List.mem_append.mp hen with hen | hen
      · exact ih.adds c s0 x V hen hb hsi hx
      · simp at hen; obtain ⟨rfl, rfl, rfl⟩ := hen
        obtain ⟨v, hv, ht⟩ := admits_tainted bad name hr ih had hx
        exact Or.inr ⟨v, hv, tainted_mono bad ht hg.1 hg.2⟩
    | meetJoin c a i x' e ha hai _ hj hi =>
      refine ⟨pins_upd_ok bad ih rfl hg.1 hg.2 ?_, adds_keep bad ih rfl hg.1 hg.2⟩
      intro _ _ q hq hb
      rcases List.mem_cons.mp hq with rfl | hq
      · exact ⟨i, List.mem_cons_self,
          leaked_tainted bad name hr (reach_joins bad name hr c x' e hj hb) hi⟩
      · exact ih.pins a ha hai q hq hb

theorem hr_prefix {L M : List En} (h : L <+: M) (hne : L ≠ []) (hr : HR bad M) : HR bad L := by
  obtain ⟨t, rfl⟩ := h
  obtain ⟨a, ha, hb⟩ := hr
  refine ⟨a, ?_, hb⟩
  cases L with
  | nil => exact absurd rfl hne
  | cons y ys => simpa using ha

/-- The floor over every prefix of every copy. -/
def Floor (s : St) : Prop := ∀ c P, P <+: s.log c → Wit bad s P

theorem wit_mono {s t : St} {P : List En} (h : Wit bad s P) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) : Wit bad t P := by
  intro hr x hx hb
  obtain ⟨w, hw, h1⟩ := h hr x hx hb
  rcases h1 with h1 | h1
  · exact ⟨w, hw, Or.inl (hi w h1)⟩
  · exact ⟨w, hw, Or.inr (hf w h1)⟩

/-- Carry the floor over a step that sets copy `c0` to `L`, given the floor of `L`'s prefixes. -/
theorem floor_set {s t : St} (hw : Floor bad s) {c0 : Nat} {L : List En}
    (he : t.log = upd s.log c0 L) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) (hL : ∀ P, P <+: L → Wit bad t P) : Floor bad t := by
  intro c P hP
  rw [he] at hP
  by_cases hc : c = c0
  · subst hc; rw [upd_same] at hP; exact hL P hP
  · rw [upd_other _ _ hc] at hP; exact wit_mono bad (hw c P hP) hi hf

theorem floor_keep {s t : St} (hw : Floor bad s) (he : t.log = s.log)
    (hi : ∀ w ∈ s.ins, w ∈ t.ins) (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) : Floor bad t := by
  intro c P hP
  rw [he] at hP
  exact wit_mono bad (hw c P hP) hi hf

/-- Appending one entry: the new log's prefixes are the old log's and itself. -/
theorem floor_snoc {s t : St} (hw : Floor bad s) {c0 : Nat} {en : En}
    (he : t.log = upd s.log c0 (s.log c0 ++ [en])) (hi : ∀ w ∈ s.ins, w ∈ t.ins)
    (hf : ∀ w ∈ s.fooled, w ∈ t.fooled) (hne : s.log c0 ≠ [])
    (hnew : HR bad (s.log c0) → ∀ x, en.subject = some x → bad x = true →
      ∃ w ∈ members (s.log c0 ++ [en]), w ∈ t.ins ∨ w ∈ t.fooled) : Floor bad t := by
  refine floor_set bad hw he hi hf (fun P hP => ?_)
  rcases List.prefix_concat_iff.mp hP with rfl | hP
  · intro hr x hx hb
    rw [hr_snoc bad hne] at hr
    rcases members_snoc.mp hx with hx | hx
    · obtain ⟨w, hw', h1⟩ := wit_mono bad (hw c0 _ (List.prefix_refl _)) hi hf hr x hx hb
      exact ⟨w, members_snoc.mpr (Or.inl hw'), h1⟩
    · exact hnew hr x hx hb
  · exact wit_mono bad (hw c0 P hP) hi hf

/-- **The insider floor**, as an invariant of every copy and prefix. -/
theorem reach_floor {s : St} (h : Reach bad name s) : Floor bad s := by
  induction h with
  | init => intro c P hP; simp [init] at hP; subst hP; intro hr; simp [HR] at hr
  | @step s t hr hs ih =>
    have hg := step_grows bad name hs
    have hpe := reach_pe bad name hr
    cases hs with
    | create c a ha _ _ =>
      refine floor_set bad ih rfl hg.1 hg.2 (fun P hP => ?_)
      intro _ x hx hb
      rcases mem_members.mp hx with ⟨en, hen, hsub⟩
      have : en = .root a := by simpa using hP.subset hen
      subst this; simp [En.subject] at hsub; subst hsub; rw [ha] at hb; cases hb
    | forge c b hb _ =>
      refine floor_set bad ih rfl hg.1 hg.2 (fun P hP => ?_)
      intro hr'
      obtain ⟨a, ha, hba⟩ := hr'
      obtain ⟨y, hy⟩ : ∃ y, P.head? = some y := by
        cases P with
        | nil => simp at ha
        | cons y _ => exact ⟨y, rfl⟩
      have := prefix_head_eq hP hy
      rw [ha] at hy; cases hy
      simp at this; subst this; rw [hb] at hba; cases hba
    | fork c c' k _ =>
      refine floor_set bad ih rfl hg.1 hg.2 (fun P hP => ?_)
      exact ih c P (hP.trans (List.take_prefix k _))
    | inject c s0 x V hb0 hm =>
      refine floor_snoc bad ih rfl hg.1 hg.2 (ne_nil_of_member hm) ?_
      intro hr' y _ _
      rcases hb0 with hb0 | hb0
      · obtain ⟨w, hw, h1⟩ := ih c _ (List.prefix_refl _) hr' s0 hm hb0
        exact ⟨w, members_snoc.mpr (Or.inl hw), h1⟩
      · exact ⟨s0, members_snoc.mpr (Or.inl hm), Or.inl hb0⟩
    | injectInvite c s0 e _ hm =>
      refine floor_snoc bad ih rfl hg.1 hg.2 (ne_nil_of_member hm) ?_
      intro _ y hy; simp [En.subject] at hy
    | joinBad c x i e hb0 hl hi him =>
      refine floor_snoc bad ih rfl hg.1 hg.2 (ne_nil_of_member him) ?_
      intro hr' y hy hb
      simp [En.subject] at hy; subst hy
      rcases leaked_tainted bad name hr hl hi with h1 | h1 | h1
      · exact ⟨i, members_snoc.mpr (Or.inl him), Or.inl h1⟩
      · exact ⟨i, members_snoc.mpr (Or.inl him), Or.inr h1⟩
      · obtain ⟨w, hw, h2⟩ := ih c _ (List.prefix_refl _) hr' i him h1
        exact ⟨w, members_snoc.mpr (Or.inl hw), h2⟩
    | corrupt c _ => exact floor_keep bad ih rfl hg.1 hg.2
    | scan a p r _ _ _ => exact floor_keep bad ih rfl hg.1 hg.2
    | mint c m e h0 _ _ hmem _ _ =>
      refine floor_snoc bad ih rfl hg.1 hg.2 (ne_nil_of_member hmem) ?_
      intro _ y hy; simp [En.subject] at hy
    | phish b e j _ => exact floor_keep bad ih rfl hg.1 hg.2
    | redeem j i e _ _ _ _ => exact floor_keep bad ih rfl hg.1 hg.2
    | joinSelf c j i e hj _ _ hi ht =>
      obtain ⟨en, hen, _⟩ := ht
      refine floor_snoc bad ih rfl hg.1 hg.2 (List.ne_nil_of_mem hen) ?_
      intro _ y hy hb
      simp [En.subject] at hy; subst hy; rw [hj] at hb; cases hb
    | admit c m e h0 x _ _ _ _ => exact floor_keep bad ih rfl hg.1 hg.2
    | addName c m p hm hmi hmem _ hp hst hf =>
      refine floor_snoc bad ih rfl hg.1 hg.2 (ne_nil_of_member hmem) ?_
      intro hr' y hy hb
      simp [En.subject] at hy; subst hy
      have hok := hpe.pins m hm hmi p hp hb
      cases hpr : p.prov with
      | direct _ =>
        rw [hpr] at hok
        exact ⟨m, members_snoc.mpr (Or.inl hmem), Or.inr hok⟩
      | link _ => rw [hpr] at hst; cases hst
      | via V =>
        rw [hpr] at hok hf
        obtain ⟨v, hv, ht⟩ := hok
        have hvm := hf v hv
        rcases ht with h1 | h1 | h1
        · exact ⟨v, members_snoc.mpr (Or.inl hvm), Or.inl h1⟩
        · exact ⟨v, members_snoc.mpr (Or.inl hvm), Or.inr h1⟩
        · obtain ⟨w, hw, h2⟩ := ih c _ (List.prefix_refl _) hr' v hvm h1
          exact ⟨w, members_snoc.mpr (Or.inl hw), h2⟩
    | readd c m x V _ _ hmem _ had =>
      refine floor_snoc bad ih rfl hg.1 hg.2 (ne_nil_of_member hmem) ?_
      intro hr' y hy hb
      simp [En.subject] at hy; subst hy
      obtain ⟨w, hw, h1⟩ := ih c _ (List.prefix_refl _) hr' _ (admits_member had) hb
      exact ⟨w, members_snoc.mpr (Or.inl hw), h1⟩
    | meetAdd c a s0 x V _ _ _ _ => exact floor_keep bad ih rfl hg.1 hg.2
    | meetJoin c a i x e _ _ _ _ _ => exact floor_keep bad ih rfl hg.1 hg.2

/-- With no insider act: honest devices pin no deployment root but through a link, and every log
an honest device vouches in is honestly rooted. -/
structure Pure (s : St) : Prop where
  pins : ∀ a, bad a = false → a ∉ s.ins → ∀ p ∈ s.pins a, p.prov.strong = true → bad p.root = false
  roots : ∀ c en, en ∈ s.log c → en.vouches = true → bad en.signer = false → en.signer ∉ s.ins →
    HR bad (s.log c)

theorem not_acted {s t : St} (hg : (∀ w ∈ s.ins, w ∈ t.ins) ∧ (∀ w ∈ s.fooled, w ∈ t.fooled))
    (hn : ¬ Acted t) : ¬ Acted s := by
  rintro ⟨w, hw | hw⟩
  · exact hn ⟨w, Or.inl (hg.1 w hw)⟩
  · exact hn ⟨w, Or.inr (hg.2 w hw)⟩

theorem vouched_hr {s : St} (hp : Pure bad s) (hn : ¬ Acted s) {a c : Nat}
    (hv : vouched (s.pins a) (s.log c)) (ha : bad a = false) (hai : a ∉ s.ins) :
    HR bad (s.log c) := by
  obtain ⟨en, hen, hvo, p, hp', hr, hst, _⟩ := hv
  have hb := hp.pins a ha hai p hp' hst
  rw [hr] at hb
  exact hp.roots c en hen hvo hb (fun h => hn ⟨_, Or.inl h⟩)

theorem roots_snoc {s : St} (hp : Pure bad s) {c0 : Nat} {en : En} (hne : s.log c0 ≠ [])
    (hen : en.vouches = true → bad en.signer = false → en.signer ∉ s.ins → HR bad (s.log c0)) :
    ∀ c e, e ∈ upd s.log c0 (s.log c0 ++ [en]) c → e.vouches = true → bad e.signer = false →
      e.signer ∉ s.ins → HR bad (upd s.log c0 (s.log c0 ++ [en]) c) := by
  intro c e he hv hb hi
  by_cases hc : c = c0
  · subst hc; rw [upd_same] at he ⊢
    rw [hr_snoc bad hne]
    rcases List.mem_append.mp he with he | he
    · exact hp.roots c e he hv hb hi
    · simp at he; subst he; exact hen hv hb hi
  · rw [upd_other _ _ hc] at he ⊢; exact hp.roots c e he hv hb hi

theorem reach_pure {s : St} (h : Reach bad name s) : Acted s ∨ Pure bad s := by
  induction h with
  | init =>
    refine Or.inr ⟨fun a ha _ p hp _ => ?_, fun c en h => by simp [init] at h⟩
    simp [init] at hp; subst hp; exact ha
  | @step s t hr hs ih =>
    have hg := step_grows bad name hs
    by_cases hn : Acted t
    · exact Or.inl hn
    have hns := not_acted hg hn
    have hp : Pure bad s := ih.resolve_left hns
    have hnoins : ∀ w, w ∉ s.ins := fun w h => hns ⟨w, Or.inl h⟩
    have hnof : ∀ w, w ∉ s.fooled := fun w h => hns ⟨w, Or.inr h⟩
    have hfl := reach_floor bad name hr
    right
    cases hs with
    | create c a ha _ _ =>
      refine ⟨hp.pins, fun c' en hen hv hb hi => ?_⟩
      dsimp only at hen hi ⊢
      by_cases hc : c' = c
      · subst hc; rw [upd_same]; exact ⟨a, rfl, ha⟩
      · rw [upd_other _ _ hc] at hen ⊢; exact hp.roots c' en hen hv hb hi
    | forge c b hb' _ =>
      refine ⟨hp.pins, fun c' en hen hv hb hi => ?_⟩
      dsimp only at hen hi ⊢
      by_cases hc : c' = c
      · subst hc; rw [upd_same] at hen; simp at hen; subst hen
        simp [En.signer] at hb; rw [hb'] at hb; cases hb
      · rw [upd_other _ _ hc] at hen ⊢; exact hp.roots c' en hen hv hb hi
    | fork c c' k _ =>
      refine ⟨hp.pins, fun c'' en hen hv hb hi => ?_⟩
      dsimp only at hen hi ⊢
      by_cases hc : c'' = c'
      · subst hc; rw [upd_same] at hen ⊢
        exact hr_prefix bad (List.take_prefix k _) (List.ne_nil_of_mem hen)
          (hp.roots c en (List.mem_of_mem_take hen) hv hb hi)
      · rw [upd_other _ _ hc] at hen ⊢; exact hp.roots c'' en hen hv hb hi
    | inject c s0 x V hb0 hm =>
      refine ⟨hp.pins, roots_snoc bad hp (ne_nil_of_member hm) (fun _ hb hi => ?_)⟩
      rcases hb0 with h1 | h1
      · simp [En.signer] at hb; rw [hb] at h1; cases h1
      · exact absurd h1 hi
    | injectInvite c s0 e hb0 hm =>
      refine ⟨hp.pins, roots_snoc bad hp (ne_nil_of_member hm) (fun _ hb hi => ?_)⟩
      rcases hb0 with h1 | h1
      · simp [En.signer] at hb; rw [hb] at h1; cases h1
      · exact absurd h1 hi
    | joinBad c x i e _ _ _ him =>
      exact ⟨hp.pins, roots_snoc bad hp (ne_nil_of_member him) (fun hv => by simp [En.vouches] at hv)⟩
    | corrupt c _ => exact absurd ⟨c, Or.inl List.mem_cons_self⟩ hn
    | scan a p r _ _ hr' =>
      refine ⟨fun a' ha hai q hq hst => ?_, hp.roots⟩
      dsimp only at hq hai ⊢
      by_cases h' : a' = a
      · subst h'; rw [upd_same] at hq
        rcases mem_replace name hq with rfl | hq
        · rcases hr' with ⟨hp', _, rfl⟩ | hp'
          · exact hp'
          · exact absurd hp' (hnoins p)
        · exact hp.pins a' ha hai q hq hst
      · rw [upd_other _ _ h'] at hq; exact hp.pins a' ha hai q hq hst
    | mint c m e h0 hm hmi hmem hv _ =>
      refine ⟨hp.pins, roots_snoc bad hp (ne_nil_of_member hmem) (fun _ _ _ => ?_)⟩
      exact vouched_hr bad hp hns hv hm hmi
    | phish b e j _ => exact ⟨hp.pins, hp.roots⟩
    | redeem j i e _ _ _ _ =>
      refine ⟨fun a' ha hai q hq hst => ?_, hp.roots⟩
      dsimp only at hq hai ⊢
      by_cases h' : a' = j
      · subst h'; rw [upd_same] at hq
        rcases List.mem_cons.mp hq with rfl | hq
        · simp [Prov.strong] at hst
        · exact hp.pins a' ha hai q hq hst
      · rw [upd_other _ _ h'] at hq; exact hp.pins a' ha hai q hq hst
    | joinSelf c j i e _ _ _ _ ht =>
      obtain ⟨en, hen, _⟩ := ht
      exact ⟨hp.pins, roots_snoc bad hp (List.ne_nil_of_mem hen)
        (fun hv => by simp [En.vouches] at hv)⟩
    | admit c m e h0 x hm hmi hmint hi =>
      refine ⟨fun a' ha hai q hq hst => ?_, hp.roots⟩
      dsimp only at hq hai ⊢
      by_cases h' : a' = m
      · subst h'; rw [upd_same] at hq
        rcases mem_replace name hq with rfl | hq
        · cases hx : bad x
          · rfl
          · exact absurd (admit_fooled bad name hr hm hmi hmint hi hx) (hnof _)
        · exact hp.pins a' ha hai q hq hst
      · rw [upd_other _ _ h'] at hq; exact hp.pins a' ha hai q hq hst
    | addName c m p hm hmi hmem hv _ _ _ =>
      refine ⟨hp.pins, roots_snoc bad hp (ne_nil_of_member hmem) (fun _ _ _ => ?_)⟩
      exact vouched_hr bad hp hns hv hm hmi
    | readd c m x V hm hmi hmem hv _ =>
      refine ⟨hp.pins, roots_snoc bad hp (ne_nil_of_member hmem) (fun _ _ _ => ?_)⟩
      exact vouched_hr bad hp hns hv hm hmi
    | meetAdd c a s0 x V ha hai hv hen =>
      refine ⟨fun a' ha' hai' q hq hst => ?_, hp.roots⟩
      dsimp only at hq hai' ⊢
      by_cases h' : a' = a
      · subst h'; rw [upd_same] at hq
        rcases List.mem_cons.mp hq with rfl | hq
        · cases hx : bad x
          · rfl
          · have hhr := vouched_hr bad hp hns hv ha hai
            have hxm : x ∈ members (s.log c) := mem_members.mpr ⟨_, hen, rfl⟩
            obtain ⟨w, _, hw⟩ := hfl c _ (List.prefix_refl _) hhr x hxm hx
            exact absurd ⟨w, hw⟩ hns
        · exact hp.pins a' ha' hai' q hq hst
      · rw [upd_other _ _ h'] at hq; exact hp.pins a' ha' hai' q hq hst
    | meetJoin c a i x e ha hai hv hj _ =>
      refine ⟨fun a' ha' hai' q hq hst => ?_, hp.roots⟩
      dsimp only at hq hai' ⊢
      by_cases h' : a' = a
      · subst h'; rw [upd_same] at hq
        rcases List.mem_cons.mp hq with rfl | hq
        · cases hx : bad x
          · rfl
          · have hhr := vouched_hr bad hp hns hv ha hai
            have hxm : x ∈ members (s.log c) := mem_members.mpr ⟨_, hj, rfl⟩
            obtain ⟨w, _, hw⟩ := hfl c _ (List.prefix_refl _) hhr x hxm hx
            exact absurd ⟨w, hw⟩ hns
        · exact hp.pins a' ha' hai' q hq hst
      · rw [upd_other _ _ h'] at hq; exact hp.pins a' ha' hai' q hq hst

/-- A pin from this device's own act. -/
def Pin.direct (p : Pin) : Prop := ∃ src, p.prov = .direct src

/-- One direct root a user, per honest device. -/
def OneRoot (s : St) : Prop :=
  ∀ a, ∀ p ∈ s.pins a, ∀ q ∈ s.pins a, p.direct → q.direct → name p.root = name q.root →
    p.root = q.root

theorem replace_one {l : List Pin} (h : ∀ p ∈ l, ∀ q ∈ l, p.direct → q.direct →
    name p.root = name q.root → p.root = q.root) (n : Pin) :
    ∀ p ∈ replace name l n, ∀ q ∈ replace name l n, p.direct → q.direct →
      name p.root = name q.root → p.root = q.root := by
  intro p hp q hq hpd hqd hn
  simp only [replace, List.mem_cons, List.mem_filter, bne_iff_ne, ne_eq] at hp hq
  rcases hp with rfl | ⟨hp, hpn⟩ <;> rcases hq with rfl | ⟨hq, hqn⟩
  · rfl
  · exact absurd hn.symm hqn
  · exact absurd hn hpn
  · exact h p hp q hq hpd hqd hn

theorem one_add {l : List Pin} (h : ∀ p ∈ l, ∀ q ∈ l, p.direct → q.direct →
    name p.root = name q.root → p.root = q.root) (n : Pin) (hn : ¬ n.direct) :
    ∀ p ∈ n :: l, ∀ q ∈ n :: l, p.direct → q.direct →
      name p.root = name q.root → p.root = q.root := by
  intro p hp q hq hpd hqd he
  rcases List.mem_cons.mp hp with rfl | hp
  · exact absurd hpd hn
  rcases List.mem_cons.mp hq with rfl | hq
  · exact absurd hqd hn
  exact h p hp q hq hpd hqd he

theorem one_upd {pins : Nat → List Pin} (h : ∀ a, ∀ p ∈ pins a, ∀ q ∈ pins a, p.direct →
    q.direct → name p.root = name q.root → p.root = q.root) (k : Nat) (l : List Pin)
    (hl : ∀ p ∈ l, ∀ q ∈ l, p.direct → q.direct → name p.root = name q.root → p.root = q.root) :
    ∀ a, ∀ p ∈ upd pins k l a, ∀ q ∈ upd pins k l a, p.direct → q.direct →
      name p.root = name q.root → p.root = q.root := by
  intro a
  by_cases ha : a = k
  · subst ha; rw [upd_same]; exact hl
  · rw [upd_other _ _ ha]; exact h a

/-- **One root.** An honest device holds one direct root for each user: its own act on another
root of the same user replaces it, a pin through a room adds no direct root, and a received link
naming a user it pins another root of files nothing (L01, L04). -/
theorem one_root {s : St} (h : Reach bad name s) : OneRoot name s := by
  induction h with
  | init =>
    intro a p hp q hq _ _ _
    simp [init] at hp hq; subst hp; subst hq; rfl
  | step _ hs ih =>
    cases hs with
    | scan a p r _ _ _ => exact one_upd name ih a _ (replace_one name (ih a) _)
    | admit c m e h0 x _ _ _ _ => exact one_upd name ih m _ (replace_one name (ih m) _)
    | redeem j i e _ _ _ _ =>
      exact one_upd name ih j _ (one_add name (ih j) _ (by rintro ⟨_, h⟩; cases h))
    | meetAdd c a s0 x V _ _ _ _ =>
      exact one_upd name ih a _ (one_add name (ih a) _ (by rintro ⟨_, h⟩; cases h))
    | meetJoin c a i x e _ _ _ _ _ =>
      exact one_upd name ih a _ (one_add name (ih a) _ (by rintro ⟨_, h⟩; cases h))
    | _ => exact ih

/-- **Room pins never replace** (L04). A step that takes a pin away from a device is that
device's own direct act on another root of the same user: a screen it scanned or the `Invited`
of its own invite. And when the root it takes is the deployment's, the device acted on an
insider's word. -/
theorem room_pin_never_replaces {s t : St} (hr : Reach bad name s) (hs : Step bad name s t)
    {a : Nat} {p : Pin} (hp : p ∈ s.pins a) (hn : p ∉ t.pins a) :
    ∃ q ∈ t.pins a, q.direct ∧ name q.root = name p.root ∧
      (bad a = false → a ∉ t.ins → bad q.root = true → a ∈ t.fooled) := by
  have ht : Reach bad name t := .step hr hs
  have hpe := reach_pe bad name ht
  have key : ∀ (k : Nat) (n : Pin) (l : List Pin), t.pins = upd s.pins k (replace name l n) →
      n.direct → (a = k → ∀ x ∈ s.pins a, x ∉ replace name l n → name x.root = name n.root) →
      ∃ q ∈ t.pins a, q.direct ∧ name q.root = name p.root ∧
        (bad a = false → a ∉ t.ins → bad q.root = true → a ∈ t.fooled) := by
    intro k n l he hd hx
    by_cases hak : a = k
    · subst hak
      refine ⟨n, by rw [he, upd_same]; exact List.mem_cons_self, hd,
        (hx rfl p hp (by rw [he, upd_same] at hn; exact hn)).symm, ?_⟩
      intro ha hai hb
      have := hpe.pins a ha hai n (by rw [he, upd_same]; exact List.mem_cons_self) hb
      obtain ⟨src, hsrc⟩ := hd
      rw [hsrc] at this; exact this
    · exact absurd (by rw [he, upd_other _ _ hak]; exact hp) hn
  cases hs with
  | scan a0 p0 r _ _ _ =>
    refine key a0 _ (s.pins a0) rfl ⟨p0, rfl⟩ (fun ha x hx hxn => ?_)
    subst ha
    apply Classical.byContradiction; intro hne
    exact hxn (List.mem_cons_of_mem _ (List.mem_filter.mpr ⟨hx, by simpa using hne⟩))
  | admit c m e h0 x _ _ _ _ =>
    refine key m _ (s.pins m) rfl ⟨h0, rfl⟩ (fun ha y hy hyn => ?_)
    subst ha
    apply Classical.byContradiction; intro hne
    exact hyn (List.mem_cons_of_mem _ (List.mem_filter.mpr ⟨hy, by simpa using hne⟩))
  | redeem j i e _ _ _ _ =>
    exfalso; apply hn; dsimp only
    by_cases h' : a = j
    · subst h'; rw [upd_same]; exact List.mem_cons_of_mem _ hp
    · rw [upd_other _ _ h']; exact hp
  | meetAdd c a0 s0 x V _ _ _ _ =>
    exfalso; apply hn; dsimp only
    by_cases h' : a = a0
    · subst h'; rw [upd_same]; exact List.mem_cons_of_mem _ hp
    · rw [upd_other _ _ h']; exact hp
  | meetJoin c a0 i x e _ _ _ _ _ =>
    exfalso; apply hn; dsimp only
    by_cases h' : a = a0
    · subst h'; rw [upd_same]; exact List.mem_cons_of_mem _ hp
    · rw [upd_other _ _ h']; exact hp
  | _ => exact absurd hp hn

/-! ## The headline theorems -/

/-- **The insider floor.** In every reachable state, in every log copy the deployment can serve
and every prefix of one (rollback and equivocation included) that an honest account roots, each
deployment account has beside it a member that is an insider (a colluding account, or one whose
stolen device is not yet cleaned out), or an honest member that by its own act trusted an
insider: scanned an insider's screen, or shared its own invite link with an insider or the
deployment. -/
theorem insider_floor {s : St} (h : Reach bad name s) {c : Nat} {P : List En}
    (hP : P <+: s.log c) (hr : HR bad P) {x : Nat} (hx : x ∈ members P) (hb : bad x = true) :
    ∃ w ∈ members P, w ∈ s.ins ∨ w ∈ s.fooled :=
  reach_floor bad name h c P hP hr x hx hb

/-- **No escalation** (L02), the floor read for one room: a colluder that is not a member of a
room, and fooled no member of it, cannot bring the deployment in, whatever rooms it shares with
that room's members. -/
theorem no_escalation {s : St} (h : Reach bad name s) {c : Nat} {P : List En}
    (hP : P <+: s.log c) (hr : HR bad P) (hc : ∀ w ∈ members P, w ∉ s.ins ∧ w ∉ s.fooled) :
    ∀ x ∈ members P, bad x = false := by
  intro x hx
  cases hb : bad x
  · rfl
  · obtain ⟨w, hw, h1⟩ := insider_floor bad name h hP hr hx hb
    rcases h1 with h1 | h1
    · exact absurd h1 (hc w hw).1
    · exact absurd h1 (hc w hw).2

/-- **No deployment member.** With no insider act anywhere, every log an honest device vouches
in is honestly rooted and holds no account the deployment holds, in every copy it can be
served. -/
theorem no_deployment_member {s : St} (h : Reach bad name s) (hn : ¬ Acted s) {a c : Nat}
    (ha : bad a = false) (hai : a ∉ s.ins) (hv : vouched (s.pins a) (s.log c)) :
    HR bad (s.log c) ∧ ∀ x ∈ members (s.log c), bad x = false := by
  have hp := (reach_pure bad name h).resolve_left hn
  have hhr := vouched_hr bad hp hn hv ha hai
  refine ⟨hhr, fun x hx => ?_⟩
  cases hb : bad x
  · rfl
  · obtain ⟨w, _, hw⟩ := insider_floor bad name h (List.prefix_refl _) hhr hx hb
    exact absurd ⟨w, hw⟩ hn

/-- **Fabricated isolated** (L01). With no insider act, an honest device trusts a log the
deployment roots only through a received link naming that very log: the one room a phished link
opens, shared with whoever sent it, in which it vouches for nobody. -/
theorem fabricated_isolated {s : St} (h : Reach bad name s) (hn : ¬ Acted s) {a c : Nat}
    (ha : bad a = false) (hai : a ∉ s.ins) (ht : trusts (s.pins a) (s.log c))
    (hr : ¬ HR bad (s.log c)) :
    ∃ i e, ⟨i, .link e⟩ ∈ s.pins a ∧ En.invite i e ∈ s.log c ∧ bad i = true := by
  have hp := (reach_pure bad name h).resolve_left hn
  obtain ⟨en, hen, hvo, p, hp', hroot, hf⟩ := ht
  cases hpr : p.prov with
  | link e =>
    refine ⟨p.root, e, ?_, ?_, ?_⟩
    · rw [← hpr]; exact hp'
    · rw [hpr] at hf; exact hf
    · cases hb : bad en.signer
      · exact absurd (hp.roots c en hen hvo hb (fun h => hn ⟨_, Or.inl h⟩)) hr
      · rw [hroot]; exact hb
  | direct _ =>
    exact absurd (vouched_hr bad hp hn ⟨en, hen, hvo, p, hp', hroot, by rw [hpr]; rfl,
      by rw [hpr]; trivial⟩ ha hai) hr
  | via V =>
    exact absurd (vouched_hr bad hp hn ⟨en, hen, hvo, p, hp', hroot, by rw [hpr]; rfl,
      hf⟩ ha hai) hr

/-- **Told alone admits** (L01's impossibility). A rule that decides which root to add for a
user from the deployment's answer alone, and admits whatever root that user honestly holds,
admits every root: the deployment's own among them. So the first contact between two people
needs a bit carried on a channel the deployment does not write. -/
theorem told_alone_admits (f : Nat → Nat → Bool)
    (complete : ∀ (honest : Nat → Nat) (u : Nat), f u (honest u) = true) (u b : Nat) :
    f u b = true :=
  complete (fun _ => b) u

/-! ## The rule this replaces -/

/-- Any member of a log adds again an account it holds, naming no basis. -/
inductive Old : St → St → Prop where
  | step {s t : St} : Step bad name s t → Old s t
  | launder (s : St) (c m x : Nat) (hm : bad m = false) (hmi : m ∉ s.ins)
      (hmem : m ∈ members (s.log c)) (hx : x ∈ members (s.log c)) :
      Old s { s with log := upd s.log c (s.log c ++ [.add m x []]) }

inductive OldReach : St → Prop where
  | init : OldReach init
  | step {s t : St} : OldReach s → Old bad name s t → OldReach t

/-- Under it `insider_floor` fails: an insider brings the deployment (2) into its own room beside
an honest member (3), that member adds it again, and another (4) who scanned the member takes it
into a room no insider is in and none of whose members trusted one. -/
theorem old_readd_escalates : ∃ s, OldReach (· == 2) id s ∧ ∃ c, HR (· == 2) (s.log c) ∧
    2 ∈ members (s.log c) ∧ ∀ w ∈ members (s.log c), w ∉ s.ins ∧ w ∉ s.fooled := by
  have h1 := OldReach.step (.init (bad := (· == 2)) (name := id))
    (.step (.create init 0 1 (by decide) (by simp [init]) rfl))
  have h2 := h1.step (.step (.corrupt _ 1 (by decide)))
  have h3 := h2.step (.step (.inject _ 0 1 3 [] (Or.inr (by decide)) (by decide)))
  have h4 := h3.step (.step (.inject _ 0 1 2 [] (Or.inr (by decide)) (by decide)))
  have h5 := h4.step (.launder _ 0 3 2 (by decide) (by decide) (by decide) (by decide))
  have h6 := h5.step (.step (.scan _ 4 3 3 (by decide) (by decide)
    (Or.inl ⟨by decide, by decide, rfl⟩)))
  have h7 := h6.step (.step (.meetAdd _ 0 4 3 2 [] (by decide) (by decide)
    ⟨.add 3 2 [], by decide, rfl, ⟨3, .direct 3⟩, by decide, rfl, rfl, trivial⟩ (by decide)))
  have h8 := h7.step (.step (.create _ 1 4 (by decide) (by decide) rfl))
  have h9 := h8.step (.step (.addName _ 1 4 ⟨3, .direct 3⟩ (by decide) (by decide) (by decide)
    ⟨.root 4, by decide, rfl, ⟨4, .direct 4⟩, by decide, rfl, rfl, trivial⟩ (by decide) rfl
    trivial))
  have h10 := h9.step (.step (.addName _ 1 4 ⟨2, .via [3]⟩ (by decide) (by decide) (by decide)
    ⟨.root 4, by decide, rfl, ⟨4, .direct 4⟩, by decide, rfl, rfl, trivial⟩ (by decide) rfl
    (show ∀ v ∈ [3], v ∈ members _ by decide)))
  exact ⟨_, h10, 1, ⟨4, rfl, rfl⟩, by decide, by decide⟩

end RoomPin
end Embedded
