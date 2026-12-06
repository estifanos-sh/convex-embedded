import Embedded.Room

/-!
# Pinned adds: no member enters a room on the deployment's word

The executable model of `docs/spec/sync/keys.yaml` (Trusted, Added, Invited, Appended) as the
O11 redesign states them: `e.readers` has no `verified` option, every audience is verified, and
the directory's answer is never a reason to add anyone.

A device adds an account only under a **pin**, and a pin comes only from a proof the deployment
cannot forge:

* its own account;
* a scan: the camera reads a root off its owner's screen (in person, QR or NFC);
* an invite it redeemed: the text names the inviter's root, and arrives by a channel the
  deployment does not write (the link's fragment through the share sheet, or a QR);
* an invite proof it verified: the invite key's signature over the `Invite` entry and the
  joiner's root, which only a holder of the link can make;
* a room it trusts: every member of an audience whose verified log holds an entry signed by an
  account it pins.

The deployment is a Dolev–Yao party. It answers the directory with any root (`told`), roots
audiences under its own accounts (`forge`), appends any entry an account it holds signs where the
log admits that signer (`inject`), delivers every term it can derive (`Derives`), and serves a
device any log it can assemble (`Served`): its own accounts' entries anywhere, and an honest
account's entry only at the place it was signed, since the signature covers the digest of every
entry before it. It never holds an honest account's device key or a link's invite seed.

* **No deployment member** (`no_deployment_member`): in every reachable state, an audience an
  honest device trusts has no member the deployment holds, whichever direction the trust runs:
  the adder's (Alice adding Bob) or the added's (Bob sealing into the audience he was added to).
* **Adds pinned** (`adds_pinned`, `told_inert`): every `Add` an honest device signed names an
  account that device pins; the directory's answer moves no pin and no log.
* **Log identity** (`served_real`, `forged_log_refused`, `forged_root_refused`,
  `copied_invite_refused`): a log the deployment serves that holds an entry an honest device
  signed is a prefix of the real log of the row its root names; a log it roots itself holds no
  honest entry, so the review's F7 forgery (its own root, a copied `Invite`, a replayed
  `Invited`) is refused by the joiner it was built for.
* **Voiding** (`key_voids_nothing`, `remove_spares_others`, `remove_voids_removed`,
  `forwarded_refused`, `invite_once`): only a `Remove` voids, and only for the account it removes, so a re-key or
  another member's removal strands no join in flight (review F8), while a removed account never
  re-enters on a link it kept (revision 2's B3).
* **Why the first contact needs a channel** (`told_alone_admits`, `in_app_redeemable`): a rule
  that admits whatever root an honest user might hold from the deployment's answer alone admits
  the deployment's root too, and a link delivered through the deployment lets it redeem the
  invite for its own account.

Accounts, audiences and invite keys are small numbers; `bad` is the set of accounts whose keys
the deployment holds, and `name` the user each root's log names, which the deployment chooses
for its own roots.
-/

namespace Embedded
namespace RoomPin

open Room (Term Derives)

/-- An audience log entry as every member device verifies it (keys.yaml, Keyring): a root naming
its account and its row, an `Add` (or an `Invited`, read as an `Add`), and an `Invite{key}`. -/
inductive En where
  | root (a A : Nat)
  | add (s x : Nat)
  | invite (s e : Nat)
deriving DecidableEq, Repr

def En.signer : En → Nat
  | .root a _ => a
  | .add s _ => s
  | .invite s _ => s

/-- The account an entry makes a member. -/
def En.subject : En → Option Nat
  | .root a _ => some a
  | .add _ x => some x
  | .invite _ _ => none

def En.inv : En → Option Nat
  | .invite _ e => some e
  | _ => none

def members (L : List En) : List Nat := L.filterMap En.subject

/-- The invite key a term is made from. -/
def idx : Term → Nat
  | .key k => k
  | .pub k => k
  | .tok k => k
  | .sig k _ _ => k

/-- A device trusts an audience once its verified log holds an entry signed by an account it
pins. The log is a hash chain, so that entry's signature covers every entry before it, the root
among them (keys.yaml, Trusted). -/
def trusts (pins : List Nat) (L : List En) : Prop := ∃ en ∈ L, en.signer ∈ pins

structure St where
  /-- Each audience's log as its honest members' devices build it. -/
  log : Nat → List En
  /-- Each account's pins. -/
  pins : Nat → List Nat
  /-- What the deployment holds: every public half, token and filed proof. -/
  know : List Term
  /-- The invite keys honest members minted. -/
  minted : List Nat
  /-- Links on the out-of-band channel: (inviter, invite key, audience). -/
  chan : List (Nat × Nat × Nat)
  /-- The directory's answers: (asker, user, root). -/
  heard : List (Nat × Nat × Nat)
  /-- Adds by name waiting on a pin: (member, audience, user). -/
  pending : List (Nat × Nat × Nat)

def upd {α : Type} (f : Nat → α) (k : Nat) (v : α) : Nat → α := fun k' => if k' = k then v else f k'

theorem upd_same {α : Type} (f : Nat → α) (k : Nat) (v : α) : upd f k v k = v := by simp [upd]

theorem upd_other {α : Type} (f : Nat → α) (k k' : Nat) (v : α) (h : k' ≠ k) : upd f k v k' = f k' := by
  simp [upd, h]

/-- Every account starts pinning itself. -/
def init : St := ⟨fun _ => [], fun a => [a], [], [], [], [], []⟩

variable (bad : Nat → Bool) (name : Nat → Nat)

/-- One step: an honest device's act or the deployment's. -/
inductive Step : St → St → Prop where
  /-- An honest account roots an audience. -/
  | create (s : St) (a A : Nat) (ha : bad a = false) (he : s.log A = []) :
      Step s { s with log := upd s.log A [.root a A] }
  /-- The deployment roots an audience under its own account. -/
  | forge (s : St) (b A : Nat) (hb : bad b = true) (he : s.log A = []) :
      Step s { s with log := upd s.log A [.root b A] }
  /-- The deployment appends an entry an account it holds signs, where the log admits that
  signer, any account named in it. -/
  | inject (s : St) (A : Nat) (en : En) (hb : bad en.signer = true)
      (hm : en.signer ∈ members (s.log A)) :
      Step s { s with log := upd s.log A (s.log A ++ [en]) }
  /-- The directory answers a root for a user: recorded, trusted by nothing. -/
  | told (s : St) (a u r : Nat) : Step s { s with heard := (a, u, r) :: s.heard }
  /-- A member adds a user by name under a root it pins naming that user. -/
  | addName (s : St) (m A u r : Nat) (hm : bad m = false) (hmem : m ∈ members (s.log A))
      (ht : trusts (s.pins m) (s.log A)) (hr : r ∈ s.pins m) (hn : name r = u) :
      Step s { s with log := upd s.log A (s.log A ++ [.add m r]) }
  /-- A member adds a user it pins no root of: the add waits, appending nothing. -/
  | pend (s : St) (m A u : Nat) (hm : bad m = false) (hn : ∀ r ∈ s.pins m, name r ≠ u) :
      Step s { s with pending := (m, A, u) :: s.pending }
  /-- A camera reads a root off its owner's screen. -/
  | scan (s : St) (a r : Nat) (hr : bad r = false) :
      Step s { s with pins := upd s.pins a (r :: s.pins a) }
  /-- A member mints an invite: the log takes its public half, the deployment learns the public
  half and the token the minting device registers, and the link goes out of band. The token is
  expanded from the seed, so a log reader does not compute it (review F6). -/
  | mint (s : St) (m A e : Nat) (hm : bad m = false) (hmem : m ∈ members (s.log A))
      (ht : trusts (s.pins m) (s.log A)) (hf : ∀ t ∈ s.know, idx t ≠ e) (hn : e ∉ s.minted) :
      Step s { s with
        log := upd s.log A (s.log A ++ [.invite m e]), minted := e :: s.minted,
        know := .pub e :: s.know, chan := (m, e, A) :: s.chan }
  /-- An honest user redeems a link: pins the inviter the text names and files its proof. -/
  | redeem (s : St) (j i e A : Nat) (hj : bad j = false) (hc : (i, e, A) ∈ s.chan) :
      Step s { s with
        pins := upd s.pins j (i :: s.pins j), know := .sig e A j :: s.know }
  /-- The inviter's device appends `Invited` on a proof the deployment delivered, verified under
  its own `Invite`'s key, and pins the account it names. Only the inviter appends (review F7,
  F9). -/
  | invited (s : St) (m A e x : Nat) (hm : bad m = false) (hmem : m ∈ members (s.log A))
      (ht : trusts (s.pins m) (s.log A)) (hi : En.invite m e ∈ s.log A)
      (hp : Derives s.know (.sig e A x)) :
      Step s { s with
        log := upd s.log A (s.log A ++ [.add m x]), pins := upd s.pins m (x :: s.pins m) }
  /-- A member pins every member of an audience it trusts: met through a room. -/
  | meet (s : St) (a A : Nat) (ha : bad a = false) (hmem : a ∈ members (s.log A))
      (ht : trusts (s.pins a) (s.log A)) :
      Step s { s with pins := upd s.pins a (members (s.log A) ++ s.pins a) }

inductive Reach : St → Prop where
  | init : Reach init
  | step {s t : St} : Reach s → Step bad name s t → Reach t

/-- An audience an honest account roots. -/
def HR (L : List En) : Prop := ∃ a A, L.head? = some (.root a A) ∧ bad a = false

/-- A log is good: one an honest account roots holds only honest signers, honest members and
honestly minted invites; any other holds only the deployment's signers. -/
def Good (M : List Nat) (L : List En) : Prop :=
  (HR bad L → ∀ en ∈ L, bad en.signer = false ∧ (∀ x, en.subject = some x → bad x = false) ∧
    (∀ e, en.inv = some e → e ∈ M)) ∧
  (¬ HR bad L → ∀ en ∈ L, bad en.signer = true)

structure Inv (s : St) : Prop where
  pins : ∀ a, bad a = false → ∀ r ∈ s.pins a, bad r = false
  logs : ∀ A, Good bad s.minted (s.log A)
  named : ∀ A a A', (s.log A).head? = some (.root a A') → A' = A
  pinned : ∀ A m x, .add m x ∈ s.log A → bad m = false → x ∈ s.pins m
  secret : ∀ e ∈ s.minted, Term.key e ∉ s.know
  proofs : ∀ e A x, Term.sig e A x ∈ s.know → e ∈ s.minted → bad x = false
  chan : ∀ c ∈ s.chan, bad c.1 = false ∧ c.2.1 ∈ s.minted

theorem init_inv : Inv bad init where
  pins a ha r hr := by simp [init] at hr; subst hr; exact ha
  logs A := ⟨fun _ en h => by simp [init] at h, fun _ en h => by simp [init] at h⟩
  named A a A' h := by simp [init] at h
  pinned A m x h := by simp [init] at h
  secret e h := by simp [init] at h
  proofs e A x h := by simp [init] at h
  chan c h := by simp [init] at h

theorem ne_nil_of_member {L : List En} {x : Nat} (h : x ∈ members L) : L ≠ [] := by
  intro hn; subst hn; simp [members] at h

theorem head_append {L : List En} (h : L ≠ []) (en : En) : (L ++ [en]).head? = L.head? := by
  cases L with
  | nil => exact absurd rfl h
  | cons y ys => rfl

theorem hr_append {L : List En} (h : L ≠ []) (en : En) : HR bad (L ++ [en]) ↔ HR bad L := by
  simp [HR, head_append h]

theorem good_mono {M M' : List Nat} {L : List En} (hg : Good bad M L) (hs : ∀ e ∈ M, e ∈ M') :
    Good bad M' L :=
  ⟨fun hr en hen => let ⟨a, b, c⟩ := hg.1 hr en hen; ⟨a, b, fun e he => hs e (c e he)⟩, hg.2⟩

theorem good_append {M : List Nat} {L : List En} (hg : Good bad M L) (hne : L ≠ []) (en : En)
    (hh : HR bad L → bad en.signer = false ∧ (∀ x, en.subject = some x → bad x = false) ∧
      (∀ e, en.inv = some e → e ∈ M))
    (hd : ¬ HR bad L → bad en.signer = true) : Good bad M (L ++ [en]) := by
  refine ⟨fun hr x hx => ?_, fun hr x hx => ?_⟩
  · rw [hr_append bad hne] at hr
    rcases List.mem_append.mp hx with hx | hx
    · exact hg.1 hr x hx
    · simp at hx; subst hx; exact hh hr
  · rw [hr_append bad hne] at hr
    rcases List.mem_append.mp hx with hx | hx
    · exact hg.2 hr x hx
    · simp at hx; subst hx; exact hd hr

theorem good_upd {M : List Nat} {log : Nat → List En} (h : ∀ A, Good bad M (log A)) (A : Nat)
    {L : List En} (hL : Good bad M L) : ∀ A', Good bad M (upd log A L A') := by
  intro A'
  by_cases hA : A' = A
  · subst hA; rw [upd_same]; exact hL
  · rw [upd_other _ _ _ _ hA]; exact h A'

theorem named_set {log : Nat → List En}
    (h : ∀ A a A', (log A).head? = some (.root a A') → A' = A) (A : Nat) (L : List En)
    (hL : ∀ a A', L.head? = some (.root a A') → A' = A) :
    ∀ A' a A'', (upd log A L A').head? = some (.root a A'') → A'' = A' := by
  intro A' a A'' hh
  by_cases hA : A' = A
  · subst hA; rw [upd_same] at hh; exact hL a A'' hh
  · rw [upd_other _ _ _ _ hA] at hh; exact h A' a A'' hh

theorem named_append {log : Nat → List En}
    (h : ∀ A a A', (log A).head? = some (.root a A') → A' = A) (A : Nat) (hne : log A ≠ [])
    (en : En) : ∀ A' a A'', (upd log A (log A ++ [en]) A').head? = some (.root a A'') → A'' = A' :=
  named_set h A _ (fun a A' hh => by rw [head_append hne] at hh; exact h A a A' hh)

theorem pins_upd {pins : Nat → List Nat} (hp : ∀ a, bad a = false → ∀ r ∈ pins a, bad r = false)
    (k : Nat) (l : List Nat) (hl : bad k = false → ∀ r ∈ l, bad r = false) :
    ∀ a, bad a = false → ∀ r ∈ upd pins k l a, bad r = false := by
  intro a ha r hr
  by_cases h : a = k
  · subst h; rw [upd_same] at hr; exact hl ha r hr
  · rw [upd_other _ _ _ _ h] at hr; exact hp a ha r hr

theorem pins_upd_mono {pins : Nat → List Nat} {k : Nat} {l : List Nat}
    (hl : ∀ r ∈ pins k, r ∈ l) : ∀ a r, r ∈ pins a → r ∈ upd pins k l a := by
  intro a r hr
  by_cases h : a = k
  · subst h; rw [upd_same]; exact hl r hr
  · rw [upd_other _ _ _ _ h]; exact hr

/-- A log an honest device trusts is honestly rooted: an honest signer never signs in one the
deployment roots. -/
theorem trusted_hr {s : St} (hi : Inv bad s) {a A : Nat} (ha : bad a = false)
    (ht : trusts (s.pins a) (s.log A)) : HR bad (s.log A) := by
  apply Classical.byContradiction
  intro hn
  obtain ⟨en, hen, hs⟩ := ht
  have h1 := (hi.logs A).2 hn en hen
  have h2 := hi.pins a ha _ hs
  rw [h1] at h2; cases h2

theorem trusted_clean {s : St} (hi : Inv bad s) {a A : Nat} (ha : bad a = false)
    (ht : trusts (s.pins a) (s.log A)) : ∀ x ∈ members (s.log A), bad x = false := by
  have hr := trusted_hr bad hi ha ht
  intro x hx
  obtain ⟨en, hen, hs⟩ := List.mem_filterMap.mp hx
  exact ((hi.logs A).1 hr en hen).2.1 x hs

/-- No proof for an honest invite names an account the deployment holds, whatever it derives. -/
theorem derived_honest {s : St} (hi : Inv bad s) {e A x : Nat} (he : e ∈ s.minted)
    (hp : Derives s.know (.sig e A x)) : bad x = false := by
  rcases Room.forge_needs_key hp with h | h
  · exact hi.proofs e A x h he
  · exact absurd h (hi.secret e he)

theorem pinned_append {s : St} (hi : Inv bad s) (A : Nat) (en : En) (pins' : Nat → List Nat)
    (hmono : ∀ a r, r ∈ s.pins a → r ∈ pins' a)
    (hen : ∀ m x, en = .add m x → bad m = false → x ∈ pins' m) :
    ∀ A' m x, .add m x ∈ upd s.log A (s.log A ++ [en]) A' → bad m = false → x ∈ pins' m := by
  intro A' m x hx hm
  by_cases hA : A' = A
  · subst hA
    rw [upd_same] at hx
    rcases List.mem_append.mp hx with hx | hx
    · exact hmono _ _ (hi.pinned A' m x hx hm)
    · simp at hx; exact hen m x hx.symm hm
  · rw [upd_other _ _ _ _ hA] at hx
    exact hmono _ _ (hi.pinned A' m x hx hm)

theorem pinned_root {s : St} (hi : Inv bad s) (A : Nat) (L : List En) (pins' : Nat → List Nat)
    (hmono : ∀ a r, r ∈ s.pins a → r ∈ pins' a) (hL : ∀ m x, .add m x ∉ L) :
    ∀ A' m x, .add m x ∈ upd s.log A L A' → bad m = false → x ∈ pins' m := by
  intro A' m x hx hm
  by_cases hA : A' = A
  · subst hA; rw [upd_same] at hx; exact absurd hx (hL m x)
  · rw [upd_other _ _ _ _ hA] at hx; exact hmono _ _ (hi.pinned A' m x hx hm)

theorem step_inv {s t : St} (hi : Inv bad s) (h : Step bad name s t) : Inv bad t := by
  cases h with
  | create a A ha he =>
    refine ⟨hi.pins, ?_, named_set hi.named A _ (fun a' A' hh => by simp at hh; exact hh.2.symm),
      pinned_root bad hi A _ _ (fun _ _ h => h) (fun m x => by simp), hi.secret, hi.proofs,
      hi.chan⟩
    refine good_upd bad hi.logs A ⟨fun _ en hen => ?_, fun hn en hen => ?_⟩
    · simp at hen; subst hen
      exact ⟨ha, fun x hx => by simp [En.subject] at hx; subst hx; exact ha,
        fun e hx => by simp [En.inv] at hx⟩
    · exact absurd ⟨a, A, rfl, ha⟩ hn
  | forge b A hb he =>
    refine ⟨hi.pins, ?_, named_set hi.named A _ (fun a' A' hh => by simp at hh; exact hh.2.symm),
      pinned_root bad hi A _ _ (fun _ _ h => h) (fun m x => by simp), hi.secret, hi.proofs,
      hi.chan⟩
    refine good_upd bad hi.logs A ⟨fun hr en hen => ?_, fun _ en hen => ?_⟩
    · obtain ⟨a, A', ha, hba⟩ := hr
      simp at ha; obtain ⟨rfl, rfl⟩ := ha; rw [hb] at hba; cases hba
    · simp at hen; subst hen; exact hb
  | inject A en hb hm =>
    have hne := ne_nil_of_member hm
    refine ⟨hi.pins, ?_, named_append hi.named A hne en, ?_, hi.secret, hi.proofs, hi.chan⟩
    · refine good_upd bad hi.logs A (good_append bad (hi.logs A) hne en (fun hr => ?_) (fun _ => hb))
      obtain ⟨e', he', hs⟩ := List.mem_filterMap.mp hm
      have := ((hi.logs A).1 hr e' he').2.1 _ hs
      rw [hb] at this; cases this
    · exact pinned_append bad hi A en s.pins (fun _ _ h => h) (fun m x hx hm' => by
        subst hx; simp [En.signer] at hb; rw [hb] at hm'; cases hm')
  | told a u r => exact ⟨hi.pins, hi.logs, hi.named, hi.pinned, hi.secret, hi.proofs, hi.chan⟩
  | addName m A u r hm hmem ht hr hn =>
    have hne := ne_nil_of_member hmem
    have hhr := trusted_hr bad hi hm ht
    refine ⟨hi.pins, ?_, named_append hi.named A hne _, ?_, hi.secret, hi.proofs, hi.chan⟩
    · refine good_upd bad hi.logs A (good_append bad (hi.logs A) hne _
        (fun _ => ⟨by simp [En.signer, hm], ?_, ?_⟩) (fun hn' => absurd hhr hn'))
      · intro x hx; simp [En.subject] at hx; subst hx; exact hi.pins m hm r hr
      · intro e hx; simp [En.inv] at hx
    · exact pinned_append bad hi A _ s.pins (fun _ _ h => h) (fun m' x hx _ => by
        simp at hx; obtain ⟨rfl, rfl⟩ := hx; exact hr)
  | pend m A u hm hn => exact ⟨hi.pins, hi.logs, hi.named, hi.pinned, hi.secret, hi.proofs, hi.chan⟩
  | scan a r hr =>
    have hmono := pins_upd_mono (pins := s.pins) (k := a) (l := r :: s.pins a)
      (fun x hx => List.mem_cons_of_mem _ hx)
    refine ⟨pins_upd bad hi.pins a _ (fun ha x hx => ?_), hi.logs, hi.named,
      fun A m x hx hm => hmono _ _ (hi.pinned A m x hx hm), hi.secret, hi.proofs, hi.chan⟩
    rcases List.mem_cons.mp hx with rfl | hx
    · exact hr
    · exact hi.pins a ha x hx
  | mint m A e hm hmem ht hf hn =>
    have hne := ne_nil_of_member hmem
    have hhr := trusted_hr bad hi hm ht
    have hsub : ∀ x ∈ s.minted, x ∈ e :: s.minted := fun x hx => List.mem_cons_of_mem _ hx
    refine ⟨hi.pins, ?_, named_append hi.named A hne _, ?_, ?_, ?_, ?_⟩
    · refine good_upd bad (fun A'' => good_mono bad (hi.logs A'') hsub) A
        (good_append bad (good_mono bad (hi.logs A) hsub) hne _
          (fun _ => ⟨by simp [En.signer, hm], ?_, ?_⟩) (fun hn' => absurd hhr hn'))
      · intro x hx; simp [En.subject] at hx
      · intro e' hx; simp [En.inv] at hx; subst hx; exact List.mem_cons_self
    · exact pinned_append bad hi A _ s.pins (fun _ _ h => h) (fun m' x hx _ => by simp at hx)
    · intro e' he' hk
      simp only [List.mem_cons, reduceCtorEq, false_or] at hk
      rcases List.mem_cons.mp he' with rfl | he'
      · exact hf _ hk rfl
      · exact hi.secret e' he' hk
    · intro e' A' x hk he'
      simp only [List.mem_cons, reduceCtorEq, false_or] at hk
      rcases List.mem_cons.mp he' with rfl | he'
      · exact absurd rfl (hf _ hk)
      · exact hi.proofs e' A' x hk he'
    · intro c hc
      rcases List.mem_cons.mp hc with rfl | hc
      · exact ⟨hm, List.mem_cons_self⟩
      · exact ⟨(hi.chan c hc).1, List.mem_cons_of_mem _ (hi.chan c hc).2⟩
  | redeem j i e A hj hc =>
    have hmono := pins_upd_mono (pins := s.pins) (k := j) (l := i :: s.pins j)
      (fun x hx => List.mem_cons_of_mem _ hx)
    refine ⟨pins_upd bad hi.pins j _ (fun ha x hx => ?_), hi.logs, hi.named,
      fun A m x hx hm => hmono _ _ (hi.pinned A m x hx hm), ?_, ?_, hi.chan⟩
    · rcases List.mem_cons.mp hx with rfl | hx
      · exact (hi.chan _ hc).1
      · exact hi.pins j ha x hx
    · intro e' he' hk
      simp only [List.mem_cons, reduceCtorEq, false_or] at hk
      exact hi.secret e' he' hk
    · intro e' A' x hk he'
      rcases List.mem_cons.mp hk with hk | hk
      · simp at hk; obtain ⟨rfl, rfl, rfl⟩ := hk; exact hj
      · exact hi.proofs e' A' x hk he'
  | invited m A e x hm hmem ht hinv hp =>
    have hne := ne_nil_of_member hmem
    have hhr := trusted_hr bad hi hm ht
    have hemint : e ∈ s.minted := ((hi.logs A).1 hhr _ hinv).2.2 e rfl
    have hx := derived_honest bad hi hemint hp
    have hmono := pins_upd_mono (pins := s.pins) (k := m) (l := x :: s.pins m)
      (fun y hy => List.mem_cons_of_mem _ hy)
    refine ⟨pins_upd bad hi.pins m _ (fun ha y hy => ?_), ?_, named_append hi.named A hne _, ?_,
      hi.secret, hi.proofs, hi.chan⟩
    · rcases List.mem_cons.mp hy with rfl | hy
      · exact hx
      · exact hi.pins m ha y hy
    · refine good_upd bad hi.logs A (good_append bad (hi.logs A) hne _
        (fun _ => ⟨by simp [En.signer, hm], ?_, ?_⟩) (fun hn' => absurd hhr hn'))
      · intro y hy; simp [En.subject] at hy; subst hy; exact hx
      · intro e' hy; simp [En.inv] at hy
    · exact pinned_append bad hi A _ _ hmono (fun m' y hy _ => by
        simp at hy; obtain ⟨rfl, rfl⟩ := hy; simp [upd])
  | meet a A ha hmem ht =>
    have hclean := trusted_clean bad hi ha ht
    have hmono := pins_upd_mono (pins := s.pins) (k := a) (l := members (s.log A) ++ s.pins a)
      (fun y hy => List.mem_append_right _ hy)
    refine ⟨pins_upd bad hi.pins a _ (fun ha' y hy => ?_), hi.logs, hi.named,
      fun A m x hx hm => hmono _ _ (hi.pinned A m x hx hm), hi.secret, hi.proofs, hi.chan⟩
    rcases List.mem_append.mp hy with hy | hy
    · exact hclean y hy
    · exact hi.pins a ha' y hy

theorem reach_inv {s : St} (h : Reach bad name s) : Inv bad s := by
  induction h with
  | init => exact init_inv bad
  | step _ hs ih => exact step_inv bad name ih hs

/-- **No deployment member.** In every reachable state, an audience an honest device trusts holds
no account the deployment holds keys of. It covers both directions: the member adding (Alice
adds only under a pin) and the account added (Bob seals into an audience only once its log holds
an entry signed by an account he pins, so a room the deployment roots and adds him to is never
one he trusts). -/
theorem no_deployment_member {s : St} (h : Reach bad name s) {a A : Nat} (ha : bad a = false)
    (ht : trusts (s.pins a) (s.log A)) : ∀ x ∈ members (s.log A), bad x = false :=
  trusted_clean bad (reach_inv bad name h) ha ht

/-- **Pins honest.** Every root an honest account pins is honest: a pin comes from its own
account, a scan, a link, an invite proof or a room it trusts, never from the directory. -/
theorem pins_honest {s : St} (h : Reach bad name s) {a : Nat} (ha : bad a = false) :
    ∀ r ∈ s.pins a, bad r = false :=
  (reach_inv bad name h).pins a ha

/-- **Adds pinned.** Every `Add` an honest device signed names an account that device pins: a
member's device acted on a proof the deployment cannot forge. -/
theorem adds_pinned {s : St} (h : Reach bad name s) {A m x : Nat} (hx : En.add m x ∈ s.log A)
    (hm : bad m = false) : x ∈ s.pins m :=
  (reach_inv bad name h).pinned A m x hx hm

/-- **Told inert.** The directory's answer moves no log and no pin. -/
theorem told_inert (s : St) (a u r : Nat) :
    ({ s with heard := (a, u, r) :: s.heard } : St).log = s.log ∧
    ({ s with heard := (a, u, r) :: s.heard } : St).pins = s.pins :=
  ⟨rfl, rfl⟩

/-- **TOFU closed.** Revision 2's `verified: false` attack, the directory answering the
deployment's root 99 for Bob, never puts 99 in a room an honest device trusts. -/
theorem tofu_closed (h99 : bad 99 = true) {s : St} (h : Reach bad name s) {a A : Nat}
    (ha : bad a = false) (ht : trusts (s.pins a) (s.log A)) : 99 ∉ members (s.log A) := by
  intro hm
  have := no_deployment_member bad name h ha ht 99 hm
  rw [h99] at this; cases this

/-! ## Log identity: what the deployment can serve a device -/

/-- What the deployment can serve a device as an audience's log: an entry an account it holds
signs at any place, and an honest account's entry only at the place it signed it, for its
signature covers `prev`, the digest of every entry before it (keys.yaml, Keyring). Every verifier
admits an entry past the root only signed by a member of the entries before it (Attributed,
Generation). -/
def Served (s : St) (L : List En) : Prop :=
  ∀ i (h : i < L.length),
    (bad L[i].signer = false → ∃ A, L.take (i + 1) <+: s.log A) ∧
    (0 < i → L[i].signer ∈ members (L.take i))

theorem prefix_head {L M : List En} (h : L <+: M) (hne : L ≠ []) : M.head? = L.head? := by
  obtain ⟨t, rfl⟩ := h
  cases L with
  | nil => exact absurd rfl hne
  | cons y ys => rfl

theorem members_prefix {L M : List En} (h : L <+: M) : ∀ x ∈ members L, x ∈ members M := by
  intro x hx
  obtain ⟨en, hen, hs⟩ := List.mem_filterMap.mp hx
  exact List.mem_filterMap.mpr ⟨en, h.subset hen, hs⟩

/-- A real log holding an honest signer is honestly rooted. -/
theorem honest_entry_hr {s : St} (hi : Inv bad s) {A : Nat} {en : En} (hen : en ∈ s.log A)
    (hs : bad en.signer = false) : HR bad (s.log A) := by
  apply Classical.byContradiction
  intro hn
  have := (hi.logs A).2 hn en hen
  rw [hs] at this; cases this

/-- **Served real.** A log the deployment serves that holds an entry an honest account signed is
a prefix of an honestly rooted real log: past the honest entry, an entry the deployment signs
needs a signer the clean prefix makes a member, and it makes none of the deployment's. -/
theorem served_real {s : St} (hi : Inv bad s) {L : List En} (hL : Served bad s L)
    {j : Nat} (hj : j < L.length) (hs : bad L[j].signer = false) :
    ∃ A, L <+: s.log A ∧ HR bad (s.log A) := by
  have step : ∀ k, j < k → k ≤ L.length → ∃ A, L.take k <+: s.log A ∧ HR bad (s.log A) := by
    intro k
    induction k with
    | zero => intro h; omega
    | succ k ih =>
      intro hjk hk
      have hkl : k < L.length := by omega
      by_cases hb : bad L[k].signer = false
      · obtain ⟨A, hA⟩ := (hL k hkl).1 hb
        have hmem : L[k] ∈ s.log A := by
          apply hA.subset
          rw [List.mem_take_iff_getElem]
          exact ⟨k, by omega, rfl⟩
        exact ⟨A, hA, honest_entry_hr bad hi hmem hb⟩
      · have hjk' : j < k := by
          rcases Nat.lt_or_ge j k with h | h
          · exact h
          · have : j = k := by omega
            subst this; exact absurd hs hb
        obtain ⟨A, hA, hr⟩ := ih hjk' (by omega)
        have hsig := (hL k hkl).2 (by omega)
        have hm := members_prefix hA _ hsig
        obtain ⟨en, hen, hsub⟩ := List.mem_filterMap.mp hm
        have := ((hi.logs A).1 hr en hen).2.1 _ hsub
        exact absurd this hb
  obtain ⟨A, hA, hr⟩ := step L.length hj (Nat.le_refl _)
  rw [List.take_length] at hA
  exact ⟨A, hA, hr⟩

/-- **Forged log refused.** A log the deployment serves for row `A`, rooted naming `A`, that a
device trusts is a prefix of row `A`'s real log, and holds no member the deployment holds. -/
theorem forged_log_refused {s : St} (h : Reach bad name s) {a r A : Nat} (ha : bad a = false)
    {L : List En} (hL : Served bad s L) (hroot : L.head? = some (.root r A)) (ht : trusts (s.pins a) L) :
    L <+: s.log A ∧ ∀ x ∈ members L, bad x = false := by
  have hi := reach_inv bad name h
  obtain ⟨en, hen, hs⟩ := ht
  have hsb := hi.pins a ha _ hs
  obtain ⟨j, hj, rfl⟩ := List.getElem_of_mem hen
  obtain ⟨A', hA', hr⟩ := served_real bad hi hL hj hsb
  have hne : L ≠ [] := List.ne_nil_of_mem hen
  have hhead : (s.log A').head? = some (.root r A) := by
    rw [← hroot]; exact prefix_head hA' hne
  have hAA := hi.named A' r A hhead
  subst hAA
  refine ⟨hA', fun x hx => ?_⟩
  obtain ⟨e', he', hsub⟩ := List.mem_filterMap.mp (members_prefix hA' x hx)
  exact ((hi.logs A).1 hr e' he').2.1 x hsub

/-- **Forged root refused.** A served log the deployment roots holds no entry an honest account
signed: no honest signature carries over to it, so no honest device trusts it. -/
theorem forged_root_refused {s : St} (h : Reach bad name s) {b A : Nat} (hb : bad b = true)
    {L : List En} (hL : Served bad s L) (hroot : L.head? = some (.root b A)) :
    ∀ en ∈ L, bad en.signer = true := by
  have hi := reach_inv bad name h
  intro en hen
  apply Classical.byContradiction
  intro hn
  have hs : bad en.signer = false := by
    cases hc : bad en.signer
    · rfl
    · exact absurd hc hn
  obtain ⟨j, hj, rfl⟩ := List.getElem_of_mem hen
  obtain ⟨A', hA', a', A'', hh, hr⟩ := served_real bad hi hL hj hs
  have hne : L ≠ [] := List.ne_nil_of_mem hen
  rw [prefix_head hA' hne, hroot] at hh
  simp at hh; obtain ⟨rfl, rfl⟩ := hh
  rw [hb] at hr; cases hr

/-- **Copied invite refused** (review F7). The deployment's forgery for a joiner: its own root for
the row, the inviter's `Invite` copied, the joiner's proof replayed as an `Invited`. No reachable
deployment can serve it. -/
theorem copied_invite_refused {s : St} (h : Reach bad name s) {b i e x A : Nat}
    (hb : bad b = true) (hi : bad i = false) :
    ¬ Served bad s [.root b A, .invite i e, .add b x] := by
  intro hL
  have := forged_root_refused bad name h hb hL rfl (.invite i e) (by simp)
  simp [En.signer, hi] at this

/-! ## Voiding: only a `Remove`, and only for the account it removes -/

/-- What an audience's log and the component hold of one invite's life (keys.yaml, Invited). -/
inductive J where
  | invite (e : Nat)
  /-- A join filed for invite `e` by account `x`: the first only, one an invite. -/
  | join (e x : Nat)
  | invited (e x : Nat)
  | remove (x : Nat)
  /-- A re-key, which voids nothing. -/
  | key
deriving DecidableEq, Repr

/-- Whether `remove x` follows `invite e`. -/
def removedAfter (e x : Nat) : List J → Bool
  | [] => false
  | .invite e' :: rest => if e' = e then rest.contains (.remove x) || removedAfter e x rest
      else removedAfter e x rest
  | _ :: rest => removedAfter e x rest

/-- The account whose join on `e` the component keeps: the first filed. -/
def joined (e : Nat) : List J → Option Nat
  | [] => none
  | .join e' x :: rest => if e' = e then some x else joined e rest
  | _ :: rest => joined e rest

/-- An `Invited` of `x` on `e` is admitted only on an invite minted, the join `x` filed first,
no `Invited` on `e` yet, and no `Remove` of `x` after the invite. -/
def admits (L : List J) (e x : Nat) : Bool :=
  L.contains (.invite e) && joined e L == some x &&
    !(L.any fun j => match j with | .invited e' _ => e' == e | _ => false) &&
    !removedAfter e x L

theorem removedAfter_key (e x : Nat) : ∀ L : List J, removedAfter e x (L ++ [.key]) = removedAfter e x L
  | [] => rfl
  | .invite e' :: rest => by
    simp only [List.cons_append, removedAfter]
    rw [removedAfter_key e x rest]
    split <;> simp
  | .join _ _ :: rest => by simp only [List.cons_append, removedAfter]; exact removedAfter_key e x rest
  | .invited _ _ :: rest => by simp only [List.cons_append, removedAfter]; exact removedAfter_key e x rest
  | .remove _ :: rest => by simp only [List.cons_append, removedAfter]; exact removedAfter_key e x rest
  | .key :: rest => by simp only [List.cons_append, removedAfter]; exact removedAfter_key e x rest

theorem joined_key (e : Nat) : ∀ L : List J, joined e (L ++ [.key]) = joined e L
  | [] => rfl
  | .join e' x :: rest => by
    simp only [List.cons_append, joined]; rw [joined_key e rest]
  | .invite _ :: rest => by simp only [List.cons_append, joined]; exact joined_key e rest
  | .invited _ _ :: rest => by simp only [List.cons_append, joined]; exact joined_key e rest
  | .remove _ :: rest => by simp only [List.cons_append, joined]; exact joined_key e rest
  | .key :: rest => by simp only [List.cons_append, joined]; exact joined_key e rest

/-- **Key voids nothing.** A re-key, a device's removal from any member's account among its
causes, leaves every filed join as admissible as it was (review F8). -/
theorem key_voids_nothing (L : List J) (e x : Nat) : admits (L ++ [.key]) e x = admits L e x := by
  simp [admits, removedAfter_key, joined_key, List.any_append]

/-- **Remove spares others.** Another account's removal after Bob filed his join leaves it
admitted. -/
theorem remove_spares_others :
    admits [.invite 5, .join 5 2, .key, .remove 3] 5 2 = true := by decide

/-- **Remove voids removed.** A removed account never re-enters on an invite minted before its
removal, whatever it filed (revision 2's B3). -/
theorem remove_voids_removed :
    admits [.invite 5, .join 5 2, .remove 2] 5 2 = false ∧
    admits [.invite 5, .remove 2, .join 5 2] 5 2 = false := by decide

/-- **Forwarded refused.** A link two people redeem admits the first filer only; the second's
join is refused when filed, so neither waits on the other (review F8). -/
theorem forwarded_refused :
    admits [.invite 5, .join 5 2, .join 5 4] 5 2 = true ∧
    admits [.invite 5, .join 5 2, .join 5 4] 5 4 = false := by decide

/-- **Invite once.** An invite adds one account: once an `Invited` names it, no further one is
admitted, for that account or another. -/
theorem invite_once (L : List J) (e x y : Nat) : admits (L ++ [.invited e x]) e y = false := by
  simp [admits, List.any_append]

/-! ## Why the first contact needs a channel the deployment does not write -/

/-- **Told alone admits.** A rule that decides which root to add for a user from the deployment's
answer alone, and admits whatever root that user honestly holds, admits every root: the
deployment's own among them. No arrangement of directory answers tells an honest root from one
the deployment minted, so the first contact between two people needs a proof carried another
way: a link, a scan, or a room both already trust. -/
theorem told_alone_admits (f : Nat → Nat → Bool)
    (complete : ∀ (honest : Nat → Nat) (u : Nat), f u (honest u) = true) (u b : Nat) :
    f u b = true :=
  complete (fun _ => b) u

/-- **In-app redeemable.** A link the application delivers through its own deployment (a push,
an in-app inbox, an email its server sends) gives the deployment the invite key, and with it a
proof every member accepts for the deployment's own account. -/
theorem in_app_redeemable (e A b : Nat) :
    Derives [.key e] (.sig e A b) ∧ Room.accepts e A b (.sig e A b) = true :=
  ⟨.sign (.known (by simp)), by simp [Room.accepts]⟩

end RoomPin
end Embedded
