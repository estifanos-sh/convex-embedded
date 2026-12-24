/-!
# The self-completed join: escrow, its gate, and voiding

The executable model of `docs/spec/sync/keys.yaml` (Invited, Generation, Attributed) as revision
4 states them (L03). An `Invite{key, recipient}` carries one wrap of the newest generation to its
`recipient`, an X25519 half expanded from the link's seed; every `Key` wraps each live invite the
same way. The component releases those wraps only to the caller whose join it kept, once the
application's own join mutation admitted it, and the joiner's device then appends its own
`Invited`, wrapping the newest generation to its account. No member's device needs to be online.

* **Escrow needs the seed** (`escrow_needs_seed`): whatever the deployment holds (every token,
  recipient, escrow wrap, filed proof and `Invited`, every wrap to an account, and the keys of its
  own accounts) derives no generation it was not wrapped, without an invite's seed.
* **A join is unforgeable without the seed** (`invited_needs_seed`): an `Invited` comes only from
  the joining account's own key and a proof for that account, which only the seed makes; the
  deployment, holding the proofs honest joiners filed and none of their keys, derives an
  `Invited` for no account.
* **The token is inert** (`token_inert`, R19): knowing an invite's token derives nothing else, so
  a token leaked through an application's row costs linkability alone, which keys.yaml Invited
  closes by keeping the token out of every audience table.
* **The gate** (`escrow_gated`): the escrow reaches only the caller whose join was kept and that
  the application's join mutation admitted, and an `Invited` lands only after it did.
* **Liveness** (`join_live`): the joiner's own steps alone complete a join.
* **Voiding** (`remove_voids_older`, `key_voids_nothing`, `forwarded_refused`, `invite_once`): a
  `Remove` voids every invite minted before it, a `Key` that removes nobody voids none, one join
  an invite, one `Invited` an invite.
-/

namespace Embedded
namespace RoomJoin

/-- The terms of the join. -/
inductive T where
  /-- An invite's seed: the link. -/
  | seed (e : Nat)
  /-- The invite's recipient, the X25519 public half its seed expands to. -/
  | recip (e : Nat)
  | tok (e : Nat)
  /-- An account's key: its generation's private half and its devices' signing keys. -/
  | acct (x : Nat)
  /-- An audience generation's secret. -/
  | gen (g : Nat)
  /-- Generation `g` wrapped to invite `e`'s recipient: the escrow. -/
  | wrapI (e g : Nat)
  | wrapA (x g : Nat)
  /-- The invite key's signature over the `Invite` entry's digest and account `x`'s root. -/
  | proof (e x : Nat)
  /-- An `Invited` of account `x` on invite `e`, signed by a device of `x`. -/
  | invited (x e : Nat)
deriving DecidableEq, Repr

/-- What a party holding `K` derives (ideal HPKE, HKDF and signatures). -/
inductive Derives (K : List T) : T → Prop where
  | known {t : T} : t ∈ K → Derives K t
  | recipOf {e : Nat} : Derives K (.seed e) → Derives K (.recip e)
  | tokOf {e : Nat} : Derives K (.seed e) → Derives K (.tok e)
  | proofOf {e x : Nat} : Derives K (.seed e) → Derives K (.proof e x)
  | openI {e g : Nat} : Derives K (.wrapI e g) → Derives K (.seed e) → Derives K (.gen g)
  | openA {x g : Nat} : Derives K (.wrapA x g) → Derives K (.acct x) → Derives K (.gen g)
  | wrapIOf {e g : Nat} : Derives K (.gen g) → Derives K (.recip e) → Derives K (.wrapI e g)
  | wrapAOf {x g : Nat} : Derives K (.gen g) → Derives K (.wrapA x g)
  | sign {x e : Nat} : Derives K (.acct x) → Derives K (.proof e x) → Derives K (.invited x e)

/-- **Escrow needs the seed.** A party that holds no invite seed, does not hold generation `g`,
and holds no key of any account `g` is wrapped to in what it holds derives `g`: escrow wraps,
tokens, recipients, filed proofs and its own accounts' keys open nothing it was not given. -/
theorem escrow_needs_seed {K : List T} {g : Nat} (hs : ∀ e, T.seed e ∉ K) (hg : T.gen g ∉ K)
    (ha : ∀ x, T.wrapA x g ∈ K → T.acct x ∉ K) : ¬ Derives K (.gen g) := by
  have key : ∀ t, Derives K t → t ≠ .gen g ∧ (∀ e, t ≠ .seed e) ∧
      (∀ x, t = .acct x → T.acct x ∈ K) ∧ (∀ x, t = .wrapA x g → T.wrapA x g ∈ K) := by
    intro t h
    induction h with
    | known h =>
      refine ⟨fun he => hg (he ▸ h), fun e he => hs e (he ▸ h), fun x he => he ▸ h,
        fun x he => he ▸ h⟩
    | recipOf _ ih => exact absurd rfl (ih.2.1 _)
    | tokOf _ ih => exact absurd rfl (ih.2.1 _)
    | proofOf _ ih => exact absurd rfl (ih.2.1 _)
    | openI _ _ _ ih2 => exact absurd rfl (ih2.2.1 _)
    | @openA x g' _ _ ih1 ih2 =>
      refine ⟨?_, by simp, by simp, by simp⟩
      intro he
      cases he
      exact ha x (ih1.2.2.2 x rfl) (ih2.2.2.1 x rfl)
    | wrapIOf _ _ _ _ => exact ⟨by simp, by simp, by simp, by simp⟩
    | @wrapAOf x g' _ ih =>
      refine ⟨by simp, by simp, by simp, ?_⟩
      intro x' he
      cases he
      exact absurd rfl ih.1
    | sign _ _ _ _ => exact ⟨by simp, by simp, by simp, by simp⟩
  exact fun h => (key _ h).1 rfl

/-- **Invited needs the seed.** An `Invited` of account `x` on invite `e` comes from what the
party was handed, or from `x`'s own key together with a proof for `x` it was handed or made from
the seed. -/
theorem invited_needs_seed {K : List T} {x e : Nat} (h : Derives K (.invited x e)) :
    T.invited x e ∈ K ∨ (Derives K (.acct x) ∧ (T.proof e x ∈ K ∨ Derives K (.seed e))) := by
  cases h with
  | known h => exact Or.inl h
  | sign ha hp =>
    refine Or.inr ⟨ha, ?_⟩
    cases hp with
    | known h => exact Or.inl h
    | proofOf h => exact Or.inr h

theorem acct_known {K : List T} {x : Nat} (h : Derives K (.acct x)) : T.acct x ∈ K := by
  cases h with
  | known h => exact h

theorem seed_known {K : List T} {e : Nat} (h : Derives K (.seed e)) : T.seed e ∈ K := by
  cases h with
  | known h => exact h

/-- **The deployment forges no join.** It holds the proofs honest joiners filed, never their
keys, its own accounts' keys and no seed: it derives an `Invited` for no account it was not
handed one of. -/
theorem deployment_joins_nobody {K : List T} {x e : Nat} (hs : T.seed e ∉ K)
    (hi : T.invited x e ∉ K) (hk : T.acct x ∈ K → T.proof e x ∉ K) :
    ¬ Derives K (.invited x e) := by
  intro h
  rcases invited_needs_seed h with h1 | ⟨ha, hp | hp⟩
  · exact hi h1
  · exact hk (acct_known ha) hp
  · exact hs (seed_known hp)

/-- **Token inert** (R19). Adding an invite's token to what a party holds derives nothing else:
a token is no credential, so a token copied to every member through an application's row costs
the link between that row and the invite, and nothing more. -/
theorem token_inert {K : List T} {e : Nat} {t : T} (h : Derives (.tok e :: K) t)
    (ht : t ≠ .tok e) : Derives K t := by
  induction h with
  | known h =>
    rcases List.mem_cons.mp h with h | h
    · exact absurd h ht
    · exact .known h
  | recipOf _ ih => exact .recipOf (ih (by intro h; cases h))
  | tokOf _ ih => exact .tokOf (ih (by intro h; cases h))
  | proofOf _ ih => exact .proofOf (ih (by intro h; cases h))
  | openI _ _ ih1 ih2 => exact .openI (ih1 (by intro h; cases h)) (ih2 (by intro h; cases h))
  | openA _ _ ih1 ih2 => exact .openA (ih1 (by intro h; cases h)) (ih2 (by intro h; cases h))
  | wrapIOf _ _ ih1 ih2 => exact .wrapIOf (ih1 (by intro h; cases h)) (ih2 (by intro h; cases h))
  | wrapAOf _ ih => exact .wrapAOf (ih (by intro h; cases h))
  | sign _ _ ih1 ih2 => exact .sign (ih1 (by intro h; cases h)) (ih2 (by intro h; cases h))

/-! ## The component's gate -/

/-- What an audience's log and the component hold of invites (keys.yaml, Invited, Attributed). -/
inductive J where
  | invite (e : Nat)
  /-- A join filed for invite `e` by account `x`: the first only is kept. -/
  | join (e x : Nat)
  /-- The application's join mutation inserted `x`'s membership row under its kept join. -/
  | admitted (e x : Nat)
  /-- The component released the escrow wraps of `e` to `x`. -/
  | released (e x : Nat)
  | invited (e x : Nat)
  | remove (x : Nat)
  /-- A re-key that removes nobody (a member account's generation moved). -/
  | key
deriving DecidableEq, Repr

/-- Whether a `Remove` follows `invite e`. -/
def removedAfter (e : Nat) : List J → Bool
  | [] => false
  | .invite e' :: rest =>
    if e' = e then rest.any (fun j => match j with | .remove _ => true | _ => false) ||
      removedAfter e rest
    else removedAfter e rest
  | _ :: rest => removedAfter e rest

/-- The account whose join on `e` the component keeps: the first filed. -/
def kept (e : Nat) : List J → Option Nat
  | [] => none
  | .join e' x :: rest => if e' = e then some x else kept e rest
  | _ :: rest => kept e rest

/-- An invite is live while minted, unspent and no `Remove` follows it. -/
def live (L : List J) (e : Nat) : Bool :=
  L.contains (.invite e) && !(L.any fun j => match j with | .invited e' _ => e' == e | _ => false) &&
    !removedAfter e L

/-- The component admits an `Invited` of `x` on `e` from the caller `x` only on a live invite,
`x`'s kept join, the application's admission of it and the escrow released to it. -/
def admits (L : List J) (e x : Nat) : Bool :=
  live L e && kept e L == some x && L.contains (.admitted e x) && L.contains (.released e x)

/-- The component's steps for one audience; every check runs in the transaction it guards. -/
inductive Step : List J → List J → Prop where
  | mint (L : List J) (e : Nat) (h : L.contains (.invite e) = false) : Step L (L ++ [.invite e])
  | file (L : List J) (e x : Nat) (h : live L e = true) : Step L (L ++ [.join e x])
  /-- The application's join mutation, refused under no kept join of its caller (Admitted). -/
  | admit (L : List J) (e x : Nat) (h : live L e = true) (hk : kept e L = some x) :
      Step L (L ++ [.admitted e x])
  | release (L : List J) (e x : Nat) (h : live L e = true) (ha : L.contains (.admitted e x)) :
      Step L (L ++ [.released e x])
  | invited (L : List J) (e x : Nat) (h : admits L e x = true) : Step L (L ++ [.invited e x])
  | remove (L : List J) (x : Nat) : Step L (L ++ [.remove x])
  | key (L : List J) : Step L (L ++ [.key])

inductive Reach : List J → Prop where
  | init : Reach []
  | step {L M : List J} : Reach L → Step L M → Reach M

theorem kept_mem (e x : Nat) : ∀ L : List J, kept e L = some x → J.join e x ∈ L
  | [], hk => by simp [kept] at hk
  | .join e' y :: rest, hk => by
    simp only [kept] at hk
    split at hk
    · rename_i he; cases hk; subst he; exact List.mem_cons_self
    · exact List.mem_cons_of_mem _ (kept_mem e x rest hk)
  | .invite _ :: rest, hk => List.mem_cons_of_mem _ (kept_mem e x rest (by simpa [kept] using hk))
  | .admitted _ _ :: rest, hk => List.mem_cons_of_mem _ (kept_mem e x rest (by simpa [kept] using hk))
  | .released _ _ :: rest, hk => List.mem_cons_of_mem _ (kept_mem e x rest (by simpa [kept] using hk))
  | .invited _ _ :: rest, hk => List.mem_cons_of_mem _ (kept_mem e x rest (by simpa [kept] using hk))
  | .remove _ :: rest, hk => List.mem_cons_of_mem _ (kept_mem e x rest (by simpa [kept] using hk))
  | .key :: rest, hk => List.mem_cons_of_mem _ (kept_mem e x rest (by simpa [kept] using hk))

/-- **Escrow gated.** In every reachable log, the escrow reached only a caller the
application's join mutation admitted under its kept join, and every `Invited` follows that
release: the application's own code decides who joins (principles.Authorization), and the
deployment's word adds nobody. -/
theorem escrow_gated {L : List J} (h : Reach L) :
    (∀ e x, J.released e x ∈ L → J.admitted e x ∈ L) ∧
    (∀ e x, J.admitted e x ∈ L → J.join e x ∈ L) ∧
    (∀ e x, J.invited e x ∈ L → J.released e x ∈ L) := by
  induction h with
  | init => simp
  | @step L M _ hs ih =>
    obtain ⟨h1, h2, h3⟩ := ih
    cases hs with
    | mint e _ => refine ⟨?_, ?_, ?_⟩ <;> intro e' x h <;> simp at h ⊢ <;> simp_all
    | file e y _ => refine ⟨?_, ?_, ?_⟩ <;> intro e' x h <;> simp at h ⊢ <;> simp_all
    | admit e y _ hk =>
      refine ⟨?_, ?_, ?_⟩ <;> intro e' x h <;> simp at h ⊢
      · exact Or.inl (h1 e' x h)
      · rcases h with h | ⟨rfl, rfl⟩
        · exact h2 e' x h
        · exact kept_mem _ _ _ hk
      · exact h3 e' x h
    | release e y _ ha =>
      refine ⟨?_, ?_, ?_⟩ <;> intro e' x h <;> simp at h ⊢
      · rcases h with h | ⟨rfl, rfl⟩
        · exact h1 e' x h
        · simpa using ha
      · exact h2 e' x h
      · exact Or.inl (h3 e' x h)
    | invited e y ha =>
      refine ⟨?_, ?_, ?_⟩ <;> intro e' x h <;> simp at h ⊢
      · exact h1 e' x h
      · exact h2 e' x h
      · rcases h with h | ⟨rfl, rfl⟩
        · exact h3 e' x h
        · simp only [admits, Bool.and_eq_true, List.contains_eq_mem, decide_eq_true_eq] at ha
          exact ha.2
    | remove y => refine ⟨?_, ?_, ?_⟩ <;> intro e' x h <;> simp at h ⊢ <;> simp_all
    | key => refine ⟨?_, ?_, ?_⟩ <;> intro e' x h <;> simp at h ⊢ <;> simp_all

/-- **Join live.** From an invite minted, the joiner's own four calls complete its join: file
the proof, run the application's join mutation, read the escrow, append its `Invited`. No other
device acts. -/
theorem join_live : Reach [.invite 5, .join 5 2, .admitted 5 2, .released 5 2, .invited 5 2] :=
  .step (.step (.step (.step (.step .init (.mint [] 5 (by decide)))
    (.file _ 5 2 (by decide))) (.admit _ 5 2 (by decide) (by decide)))
    (.release _ 5 2 (by decide) (by decide))) (.invited _ 5 2 (by decide))

theorem removedAfter_snoc_remove (e y : Nat) :
    ∀ L : List J, J.invite e ∈ L → removedAfter e (L ++ [.remove y]) = true
  | [], h => by simp at h
  | j :: rest, h => by
    rcases List.mem_cons.mp h with rfl | h'
    · simp [removedAfter]
    · cases j with
      | invite e' =>
        simp only [List.cons_append, removedAfter]
        split
        · simp
        · exact removedAfter_snoc_remove e y rest h'
      | _ => simp only [List.cons_append, removedAfter]; exact removedAfter_snoc_remove e y rest h'

/-- **Remove voids older** (L03, owner 12-06). A `Remove` of any member voids every invite
minted before it, spent or not, so a removed member holding another's unspent link opens
nothing the re-key wraps: the escrow is filed to no recipient past it, and the holder is refused
at the tap. -/
theorem remove_voids_older (L : List J) (e x y : Nat) (h : J.invite e ∈ L) :
    admits (L ++ [.remove y]) e x = false := by
  simp [admits, live, removedAfter_snoc_remove e y L h]

theorem removedAfter_key (e : Nat) : ∀ L : List J, removedAfter e (L ++ [.key]) = removedAfter e L
  | [] => rfl
  | .invite e' :: rest => by
    simp only [List.cons_append, removedAfter]
    rw [removedAfter_key e rest]
    split <;> simp [List.any_append]
  | .join _ _ :: rest => by simp only [List.cons_append, removedAfter]; exact removedAfter_key e rest
  | .admitted _ _ :: rest => by
    simp only [List.cons_append, removedAfter]; exact removedAfter_key e rest
  | .released _ _ :: rest => by
    simp only [List.cons_append, removedAfter]; exact removedAfter_key e rest
  | .invited _ _ :: rest => by
    simp only [List.cons_append, removedAfter]; exact removedAfter_key e rest
  | .remove _ :: rest => by simp only [List.cons_append, removedAfter]; exact removedAfter_key e rest
  | .key :: rest => by simp only [List.cons_append, removedAfter]; exact removedAfter_key e rest

theorem kept_key (e : Nat) : ∀ L : List J, kept e (L ++ [.key]) = kept e L
  | [] => rfl
  | .join e' x :: rest => by simp only [List.cons_append, kept]; rw [kept_key e rest]
  | .invite _ :: rest => by simp only [List.cons_append, kept]; exact kept_key e rest
  | .admitted _ _ :: rest => by simp only [List.cons_append, kept]; exact kept_key e rest
  | .released _ _ :: rest => by simp only [List.cons_append, kept]; exact kept_key e rest
  | .invited _ _ :: rest => by simp only [List.cons_append, kept]; exact kept_key e rest
  | .remove _ :: rest => by simp only [List.cons_append, kept]; exact kept_key e rest
  | .key :: rest => by simp only [List.cons_append, kept]; exact kept_key e rest

/-- **Key voids nothing.** A re-key that removes nobody, a member account's generation moving,
leaves every join in flight as admissible as it was. -/
theorem key_voids_nothing (L : List J) (e x : Nat) : admits (L ++ [.key]) e x = admits L e x := by
  simp [admits, live, removedAfter_key, kept_key, List.any_append]

/-- **Forwarded refused.** A link two people redeem keeps the first filer's join; the second
is refused when it files, so neither waits on the other. -/
theorem forwarded_refused :
    admits [.invite 5, .join 5 2, .join 5 4, .admitted 5 2, .released 5 2] 5 2 = true ∧
    admits [.invite 5, .join 5 2, .join 5 4, .admitted 5 4, .released 5 4] 5 4 = false := by
  decide

/-- **Invite once.** Once an `Invited` names an invite, no further one is admitted on it. -/
theorem invite_once (L : List J) (e x y : Nat) : admits (L ++ [.invited e x]) e y = false := by
  simp [admits, live, List.any_append]

end RoomJoin
end Embedded
