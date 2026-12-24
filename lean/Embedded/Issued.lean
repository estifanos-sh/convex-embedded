/-!
# A fold of one writer's run of records issues a version its device can issue too

docs/spec/fields/log.yaml, Issued. A push carries every call a device has waiting, so two or three
keystrokes of one text reach the deployment in one push and are folded together, one fold, one
version. The rule that issued a predictable version only to a fold of one record
(`Rule.single`) gives such a fold random bits: the device cannot name the version its page answer
shows, reads its own text back, and its watch answers nothing meanwhile (`single_misses`,
`single_reads`).

The rule here (`Rule.run`): a fold that takes one writer's records alone, one or more, in counter
order, each carried by the push it runs in, each applied as its device sent it, issues the version
whose nonce is the keyed hash of the version folded from, the index the fold applied them under, each
record's rows under its own seed, their count, and the chunks the fold wrote. A sent record keeps
where its push ended, so the device folds one fold for each version between the one it holds and
the one its page answer names: each fold but the last takes the records of one push, and the last
takes records of the next push, compared after each, and stops at that push's end (`land`).

The hash is modelled by its inputs (`Nonce.keyed`), so two nonces are equal only where every input
is, and random bits (`Nonce.random`) equal no keyed nonce: the model assumes no collision, as the
rule it replaces did, and the bytes hashed frame each list by its count. `Took` does not say which
push carried a fold's records. The rule keys a fold only of records the push it runs in carried, a
prefix of them or all (`run_lands`, `split_asks`); a fold that takes a record an earlier push left
logged is the one case the rule answers with random bits and `Took` cannot tell, and nothing here
needs it. Two records may share a seed (one call that writes the text twice); the list is
positional. What is proved:

- `land_sound`: where the device's fold names the page's version, its text is the deployment's
  text at that version, and the records it marks folded are those the deployment's folds took,
  no other;
- `wrong_never`, `random_never`: a page version made by a fold that took anything else, another
  writer's record, a record applied otherwise than sent, a made key map, lands nothing;
- `run_lands`: a push of any number of records, folded as sent, lands whole with no read, each
  record folded once on the device;
- the traces: a refused call in the middle of a push (`refused_before`, `refused_after`), a record
  the fold retracted (`retracted_asks`), a second writer landing between two pushes
  (`between_asks`, `between_then`), a page answer covering two folds (`two_singles`,
  `two_runs_land`), the rule's limit, one push folded in two folds under one page answer
  (`split_asks`), and the rule this replaces on the traced run (`single_misses`);
- the work: `work_matched` (one fold a landed record; the device folds a landed run once more
  whole before it lands, so two), `work_bounded` and `miss_bounded` (a miss folds at most the
  records of one push a version the answer is ahead, whatever stands sent behind them),
  `deployment_work`. One push is as large as the backlog it carried: a device back from offline
  sends every waiting record in one, and until that push is answered each page of another
  writer's fold costs it a fold of each of them.
-/

namespace Embedded.Issued

/-- A record a device sent: the seed of its call, which no other record has, and its rows of the
field as the push carried them. -/
structure Rec where
  seed : Nat
  rows : Nat
deriving DecidableEq, Repr

/-- A version's nonce. `keyed` is the hash by its inputs: the counter and nonce folded from, the
index the records were applied under, each record's seed and rows (the first seed is the key), and
the chunks the fold wrote. -/
inductive Nonce where
  | first
  | random (draw : Nat)
  | keyed (counter : Nat) (base : Nonce) (index : Nat) (records : List Rec) (wrote : Nat)
deriving DecidableEq, Repr

abbrev Version := Nat × Nonce

/-- The text: the rows applied, in order. -/
abbrev Text := List Nat

def applied (text : Text) (records : List Rec) : Text := text ++ records.map (·.rows)

/-- The chunks a fold wrote, each by its incarnation and length: here the length written to. -/
def wrote (text : Text) (records : List Rec) : Nat := (applied text records).length

/-- The version a fold of `records` from `v` over `text` issues. -/
def issue (index : Nat) (v : Version) (text : Text) (records : List Rec) : Version :=
  (v.1 + 1, .keyed v.1 v.2 index records (wrote text records))

/-! ## The deployment -/

/-- What one fold took. `sent`: every op the fold applied is the one its device sent; `plain`: it
made no key map and numbered no new chunk. `put` is what it left in the text. -/
structure Took where
  index : Nat
  records : List Rec
  /-- records of other writers, an adoption or a seeding in the same fold -/
  alone : Bool
  sent : Bool
  plain : Bool
  put : List Nat
  draw : Nat
deriving DecidableEq, Repr

inductive Rule where
  /-- only a fold of one record is issued a keyed version -/
  | single
  /-- a fold of one writer's run of records is -/
  | run
deriving DecidableEq, Repr

def Took.keyed (rule : Rule) (t : Took) : Bool :=
  t.alone && t.sent && t.plain &&
    match rule with
    | .single => t.records.length == 1
    | .run => !t.records.isEmpty

/-- What a fold leaves in the text: its records' rows where it applied them as sent. -/
def Took.marks (t : Took) : List Nat := if t.sent then t.records.map (·.rows) else t.put

structure Fold where
  took : Took
  nonce : Nonce
deriving DecidableEq, Repr

/-- The deployment's log of one text's folds, oldest first. -/
abbrev Log := List Fold

def textOf (log : Log) : Text := log.flatMap (·.took.marks)

def versionOf (log : Log) : Version :=
  (log.length, match log.getLast? with | none => .first | some f => f.nonce)

/-- The deployment folds: Issued. -/
def fold (rule : Rule) (log : Log) (t : Took) : Log :=
  log ++ [{ took := t
            nonce := if t.keyed rule
              then (issue t.index (versionOf log) (textOf log) t.records).2
              else .random t.draw }]

/-- Every keyed nonce in the log is the one its fold's own records issue from the log before it. -/
def Wf : Log → Prop
  | log => ∀ (pre : Log) (f : Fold) (post : Log), log = pre ++ f :: post →
      (∀ c b i rs w, f.nonce = .keyed c b i rs w →
        f.took.sent = true ∧ f.took.records = rs ∧ f.took.index = i ∧
          f.nonce = (issue i (versionOf pre) (textOf pre) rs).2) ∧ f.nonce ≠ .first

theorem wf_nil : Wf [] := by
  intro pre f post h
  cases pre <;> simp at h

theorem wf_fold (rule : Rule) (log : Log) (t : Took) (h : Wf log) : Wf (fold rule log t) := by
  intro pre f post eq
  unfold fold at eq
  rcases List.append_eq_append_iff.mp eq with ⟨as, h1, h2⟩ | ⟨bs, h1, h2⟩
  · -- pre = log ++ as, [new] = as ++ f :: post
    cases as with
    | nil =>
      simp at h2
      obtain ⟨hf, hpost⟩ := h2
      subst hf
      simp at h1
      subst h1
      refine ⟨?_, ?_⟩
      · intro c b i rs w hk
        by_cases hkeyed : t.keyed rule = true
        · simp only [hkeyed, ite_true, issue] at hk
          injection hk with _ _ hi hrs _
          subst hi; subst hrs
          simp only [Took.keyed, Bool.and_eq_true] at hkeyed
          exact ⟨hkeyed.1.1.2, rfl, rfl, by simp [hkeyed, Took.keyed, issue]⟩
        · simp [hkeyed] at hk
      · by_cases hkeyed : t.keyed rule = true <;> simp [hkeyed, issue]
    | cons a as => simp at h2
  · -- log = pre ++ bs, f :: post = bs ++ [new]
    cases bs with
    | nil =>
      simp at h2
      obtain ⟨hf, hpost⟩ := h2
      simp at h1
      subst h1
      subst hf
      refine ⟨?_, ?_⟩
      · intro c b i rs w hk
        by_cases hkeyed : t.keyed rule = true
        · simp only [hkeyed, ite_true, issue] at hk
          injection hk with _ _ hi hrs _
          subst hi; subst hrs
          simp only [Took.keyed, Bool.and_eq_true] at hkeyed
          exact ⟨hkeyed.1.1.2, rfl, rfl, by simp [hkeyed, Took.keyed, issue]⟩
        · simp [hkeyed] at hk
      · by_cases hkeyed : t.keyed rule = true <;> simp [hkeyed, issue]
    | cons b bs =>
      simp at h2
      obtain ⟨hb, h3⟩ := h2
      subst hb
      exact h pre f bs h1

theorem versionOf_snoc (log : Log) (f : Fold) : versionOf (log ++ [f]) = (log.length + 1, f.nonce) := by
  simp [versionOf]

theorem textOf_append (a b : Log) : textOf (a ++ b) = textOf a ++ textOf b := by
  simp [textOf]

/-- One fold, one version, whatever the number of records it took. -/
theorem deployment_work (rule : Rule) (log : Log) (t : Took) :
    (fold rule log t).length = log.length + 1 := by
  simp [fold]

/-! ## The device -/

/-- The device's sent records of the text, not yet folded or retracted, in counter order, by the
push each went in: one field of a sent record says where its push ended. -/
abbrev Sent := List (List Rec)

/-- The last fold of a page's step, compared after each record: the records it took. -/
def last (index : Nat) (v : Version) (text : Text) (to : Version) :
    List Rec → List Rec → Option (List Rec)
  | _, [] => none
  | taken, r :: rest =>
    if issue index v text (taken ++ [r]) = to then some (taken ++ [r])
    else last index v text to (taken ++ [r]) rest

/-- Issued, the device: one fold for each version from the one it holds to the one its page answer
names. Each fold but the last takes the records of one push; the last takes records of the next
push, compared after each, and stops at that push's end. The records it lands and the text it then
holds. -/
def land (index : Nat) : Nat → Version → Text → Sent → Version → Option (List Rec × Text)
  | 0, _, _, _, _ => none
  | _, _, _, [], _ => none
  | 1, v, text, p :: _, to => (last index v text to [] p).map fun g => (g, applied text g)
  | n + 2, v, text, p :: rest, to =>
    (land index (n + 1) (issue index v text p) (applied text p) rest to).map
      fun gt => (p ++ gt.1, gt.2)

/-- The records a device folds to compare a version: one a record tried. -/
def lastWork (index : Nat) (v : Version) (text : Text) (to : Version) : List Rec → List Rec → Nat
  | _, [] => 0
  | taken, r :: rest =>
    if issue index v text (taken ++ [r]) = to then 1
    else 1 + lastWork index v text to (taken ++ [r]) rest

def work (index : Nat) : Nat → Version → Text → Sent → Version → Nat
  | 0, _, _, _, _ => 0
  | _, _, _, [], _ => 0
  | 1, v, text, p :: _, to => lastWork index v text to [] p
  | n + 2, v, text, p :: rest, to =>
    p.length + work index (n + 1) (issue index v text p) (applied text p) rest to

theorem last_issue (index : Nat) (v : Version) (text : Text) (to : Version) :
    ∀ (rest taken g : List Rec), last index v text to taken rest = some g →
      issue index v text g = to ∧ ∃ more, g = taken ++ more ∧ ∃ left, rest = more ++ left := by
  intro rest
  induction rest with
  | nil => intro taken g h; simp [last] at h
  | cons r rest ih =>
    intro taken g h
    unfold last at h
    by_cases hit : issue index v text (taken ++ [r]) = to
    · simp [hit] at h
      subst h
      exact ⟨hit, [r], rfl, rest, rfl⟩
    · simp [hit] at h
      obtain ⟨hg, more, hmore, left, hleft⟩ := ih (taken ++ [r]) g h
      exact ⟨hg, r :: more, by simp [hmore], left, by simp [hleft]⟩

/-- A fold of the log whose nonce is the one `records` issue from the version and text before it
took those records, as sent, under that index, from that nonce. -/
theorem keyed_took (index : Nat) (pre post : Log) (f : Fold) (v : Version) (text : Text)
    (records : List Rec) (wf : Wf (pre ++ f :: post))
    (h : f.nonce = (issue index v text records).2) :
    f.took.sent = true ∧ f.took.records = records ∧ f.took.index = index ∧
      v.2 = (versionOf pre).2 := by
  have hnonce : f.nonce = .keyed v.1 v.2 index records (wrote text records) := by
    simpa [issue] using h
  obtain ⟨hw, _⟩ := wf pre f post rfl
  obtain ⟨hsent, hrecs, hidx, hown⟩ := hw _ _ _ _ _ hnonce
  rw [hnonce] at hown
  simp only [issue] at hown
  injection hown with _ hbase _ _ _
  exact ⟨hsent, hrecs, hidx, hbase⟩

theorem textOf_snoc (pre : Log) (f : Fold) (records : List Rec) (hsent : f.took.sent = true)
    (hrecs : f.took.records = records) :
    applied (textOf pre) records = textOf (pre ++ [f]) := by
  rw [textOf_append]
  simp [textOf, Took.marks, hsent, hrecs, applied]

/-- The chain: a device whose last fold names the page's version stood, before each of its folds,
at the deployment's version there, and each fold of the deployment took what the device folded. -/
theorem land_chain (index : Nat) :
    ∀ (n : Nat) (pre mid : Log) (v : Version) (text : Text) (sent : Sent) (g : List Rec)
      (t : Text),
      Wf (pre ++ mid) → mid.length = n → v.1 = pre.length →
      land index n v text sent (versionOf (pre ++ mid)) = some (g, t) →
        v.2 = (versionOf pre).2 ∧
          (text = textOf pre →
            t = textOf (pre ++ mid) ∧ g = mid.flatMap (·.took.records) ∧
              (∀ f ∈ mid, f.took.index = index ∧ f.took.sent = true) ∧
              ∃ left, sent.flatten = g ++ left) := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro pre mid v text sent g t wf len hv h
    match n, mid, len, sent with
    | 0, _, _, _ => simp [land] at h
    | _ + 1, _, _, [] => simp [land] at h
    | 1, [f], _, p :: rest =>
      simp only [land, Option.map_eq_some_iff] at h
      obtain ⟨g', hlast, hpair⟩ := h
      injection hpair with hg ht
      subst hg
      obtain ⟨hissue, more, hmore, left, hleft⟩ := last_issue index v text _ p [] g' hlast
      rw [versionOf_snoc] at hissue
      obtain ⟨hsent, hrecs, hidx, hbase⟩ :=
        keyed_took index pre [] f v text g' wf (congrArg Prod.snd hissue).symm
      refine ⟨hbase, ?_⟩
      intro htext
      subst htext
      refine ⟨?_, by simp [hrecs], ?_, left ++ rest.flatten, ?_⟩
      · rw [← ht]; exact textOf_snoc pre f g' hsent hrecs
      · intro f' hf'
        simp at hf'
        subst hf'
        exact ⟨hidx, hsent⟩
      · simp at hmore
        simp [hleft, hmore]
    | n + 2, f :: mid', len, p :: rest =>
      simp only [land, Option.map_eq_some_iff] at h
      obtain ⟨⟨g', t'⟩, hland, hpair⟩ := h
      injection hpair with hg ht
      simp only at hg ht
      subst hg; subst ht
      have wf' : Wf ((pre ++ [f]) ++ mid') := by simpa using wf
      have len' : mid'.length = n + 1 := by simpa using len
      have hto : versionOf (pre ++ f :: mid') = versionOf ((pre ++ [f]) ++ mid') := by simp
      rw [hto] at hland
      obtain ⟨hmid, hrest⟩ := ih (n + 1) (by omega) (pre ++ [f]) mid' _ _ rest g' t' wf' len'
        (by simp [issue, hv]) hland
      rw [versionOf_snoc] at hmid
      obtain ⟨hsent, hrecs, hidx, hbase⟩ := keyed_took index pre mid' f v text p wf hmid.symm
      refine ⟨hbase, ?_⟩
      intro htext
      subst htext
      obtain ⟨ht, hg, hall, left, hleft⟩ := hrest (textOf_snoc pre f p hsent hrecs)
      refine ⟨by simpa using ht, by simp [hrecs, hg], ?_, left, by simp [hleft]⟩
      intro f' hf'
      simp at hf'
      rcases hf' with hf' | hf'
      · subst hf'; exact ⟨hidx, hsent⟩
      · exact hall f' hf'

/-- Where a device's fold names the version its page answer shows, the text it then holds is the
deployment's at that version, the records it marks folded are the ones those folds took and no
other, in the order it sent them, and every fold between was of its own records as sent. -/
theorem land_sound (index : Nat) (pre mid : Log) (sent : Sent) (g : List Rec) (t : Text)
    (wf : Wf (pre ++ mid))
    (h : land index mid.length (versionOf pre) (textOf pre) sent (versionOf (pre ++ mid)) =
      some (g, t)) :
    t = textOf (pre ++ mid) ∧ g = mid.flatMap (·.took.records) ∧
      (∀ f ∈ mid, f.took.index = index ∧ f.took.sent = true) ∧ ∃ left, sent.flatten = g ++ left :=
  (land_chain index mid.length pre mid _ _ sent g t wf rfl (by simp [versionOf]) h).2 rfl

/-- A page version made by a fold of another writer's records, or by one that applied a record
otherwise than its device sent it, lands nothing: the device asks. -/
theorem wrong_never (index : Nat) (pre mid : Log) (sent : Sent) (wf : Wf (pre ++ mid))
    (wrong : ∃ f ∈ mid, f.took.index ≠ index ∨ f.took.sent = false) :
    land index mid.length (versionOf pre) (textOf pre) sent (versionOf (pre ++ mid)) = none := by
  cases h : land index mid.length (versionOf pre) (textOf pre) sent (versionOf (pre ++ mid)) with
  | none => rfl
  | some gt =>
    obtain ⟨g, t⟩ := gt
    obtain ⟨_, _, hall, _⟩ := land_sound index pre mid sent g t wf h
    obtain ⟨f, hf, hbad⟩ := wrong
    obtain ⟨hidx, hsent⟩ := hall f hf
    rcases hbad with hbad | hbad
    · exact absurd hidx hbad
    · simp [hsent] at hbad

theorem last_random (index : Nat) (v : Version) (text : Text) (c d : Nat) :
    ∀ (rest taken : List Rec), last index v text (c, .random d) taken rest = none := by
  intro rest
  induction rest with
  | nil => intro taken; rfl
  | cons r rest ih => intro taken; simp [last, issue, ih]

/-- Random bits are no version a device issues: a fold that made a key map, took two writers'
records or adopted anything lands nothing by this rule. -/
theorem random_never (index : Nat) (c d : Nat) :
    ∀ (n : Nat) (v : Version) (text : Text) (sent : Sent),
      land index n v text sent (c, .random d) = none := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro v text sent
    match n, sent with
    | 0, _ => simp [land]
    | _ + 1, [] => simp [land]
    | 1, p :: _ => simp [land, last_random]
    | n + 2, p :: rest => simp [land, ih (n + 1) (by omega)]

theorem lastWork_le (index : Nat) (v : Version) (text : Text) (to : Version) :
    ∀ (rest taken : List Rec), lastWork index v text to taken rest ≤ rest.length := by
  intro rest
  induction rest with
  | nil => intro taken; simp [lastWork]
  | cons r rest ih =>
    intro taken
    unfold lastWork
    split
    · simp
    · have := ih (taken ++ [r]); simp; omega

/-- A page answer costs the device at most one fold of each record of the first pushes it sent,
one push a version the answer is ahead: a miss stops at a push's end, whatever is sent after. -/
theorem work_bounded (index : Nat) :
    ∀ (n : Nat) (v : Version) (text : Text) (sent : Sent) (to : Version),
      work index n v text sent to ≤ (sent.take n).flatten.length := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro v text sent to
    match n, sent with
    | 0, _ => simp [work]
    | _ + 1, [] => simp [work]
    | 1, p :: _ => simpa [work] using lastWork_le index v text to p []
    | n + 2, p :: rest =>
      have := ih (n + 1) (by omega) (issue index v text p) (applied text p) rest to
      simp only [work, List.take_succ_cons, List.flatten_cons, List.length_append]; omega

/-- A page answer one fold ahead that lands nothing, as every fold of another writer's is, costs
at most the records of the one push the device's first unfolded record went in. -/
theorem miss_bounded (index : Nat) (v : Version) (text : Text) (p : List Rec) (later : Sent)
    (to : Version) : work index 1 v text (p :: later) to ≤ p.length := by
  simpa using work_bounded index 1 v text (p :: later) to

theorem lastWork_matched (index : Nat) (v : Version) (text : Text) (to : Version) :
    ∀ (rest taken g : List Rec), last index v text to taken rest = some g →
      lastWork index v text to taken rest + taken.length = g.length := by
  intro rest
  induction rest with
  | nil => intro taken g h; simp [last] at h
  | cons r rest ih =>
    intro taken g h
    unfold last at h
    unfold lastWork
    by_cases hit : issue index v text (taken ++ [r]) = to
    · simp [hit] at h ⊢
      subst h
      simp; omega
    · simp [hit] at h ⊢
      have := ih (taken ++ [r]) g h
      simp at this; omega

/-- A page answer that lands records folds each of them once on the device. -/
theorem work_matched (index : Nat) :
    ∀ (n : Nat) (v : Version) (text : Text) (sent : Sent) (g : List Rec) (to : Version)
      (t : Text),
      land index n v text sent to = some (g, t) → work index n v text sent to = g.length := by
  intro n
  induction n using Nat.strongRecOn with
  | _ n ih =>
    intro v text sent g to t h
    match n, sent with
    | 0, _ => simp [land] at h
    | _ + 1, [] => simp [land] at h
    | 1, p :: _ =>
      simp only [land, Option.map_eq_some_iff] at h
      obtain ⟨g', hlast, hpair⟩ := h
      injection hpair with hg _
      subst hg
      simpa [work] using lastWork_matched index v text to p [] g' hlast
    | n + 2, p :: rest =>
      simp only [land, Option.map_eq_some_iff] at h
      obtain ⟨⟨g', t'⟩, hland, hpair⟩ := h
      injection hpair with hg _
      simp only at hg
      subst hg
      have := ih (n + 1) (by omega) _ _ rest g' to t' hland
      simp [work, this]

theorem issue_records (index : Nat) (v : Version) (text : Text) (a b : List Rec)
    (h : issue index v text a = issue index v text b) : a = b := by
  simp only [issue] at h
  injection h with _ h
  injection h

theorem last_finds (index : Nat) (v : Version) (text : Text) :
    ∀ (more taken left : List Rec), more ≠ [] →
      last index v text (issue index v text (taken ++ more)) taken (more ++ left) =
        some (taken ++ more) := by
  intro more
  induction more with
  | nil => intro taken left h; exact absurd rfl h
  | cons r more ih =>
    intro taken left _
    cases more with
    | nil => simp [last]
    | cons r' more =>
      have differ : issue index v text (taken ++ [r]) ≠ issue index v text (taken ++ r :: r' :: more) := by
        intro h
        have := congrArg List.length (issue_records index v text _ _ h)
        simp at this
      have := ih (taken ++ [r]) left (by simp)
      simp only [List.append_assoc, List.singleton_append] at this
      rw [List.cons_append, last]
      split
      · contradiction
      · exact this

/-- A push's records of one text, one or more, folded alone as their device sent them, land whole
on a device that stands at the version folded from: no read, each record folded once. The fold may
have taken only the first of the push's records (`left`), and later pushes may stand sent. -/
theorem run_lands (pre : Log) (t : Took) (left : List Rec) (later : Sent)
    (some_ : t.records ≠ []) (alone : t.alone = true) (sent : t.sent = true)
    (plain : t.plain = true) :
    land t.index 1 (versionOf pre) (textOf pre) ((t.records ++ left) :: later)
        (versionOf (fold .run pre t)) =
      some (t.records, textOf (fold .run pre t)) := by
  have keyed : t.keyed .run = true := by
    cases h : t.records with
    | nil => exact absurd h some_
    | cons r rs => simp [Took.keyed, alone, sent, plain, h]
  have hto : versionOf (fold .run pre t) =
      issue t.index (versionOf pre) (textOf pre) ([] ++ t.records) := by
    simp [fold, keyed, versionOf, issue]
  have htext : textOf (fold .run pre t) = applied (textOf pre) t.records := by
    simp [fold, textOf, Took.marks, sent, applied]
  rw [htext]
  simp only [land]
  rw [hto, last_finds t.index (versionOf pre) (textOf pre) t.records [] left some_]
  simp

/-! ## Traces

One device, index 1, typing into a text another writer, index 2, may write. A page answer that
lands nothing asks the field's chunk read, whose answer lands the deployment's head: the model
counts the read and takes its answer at once (the window it leaves open is
docs/spec/fields/base.yaml, Handed). -/

structure Dev where
  v : Version := (0, .first)
  text : Text := []
  sent : Sent
  reads : Nat := 0
  work : Nat := 0
deriving DecidableEq, Repr

def took (log : Log) (r : Rec) : Bool := log.any fun f => f.took.records.contains r

/-- The sent records left once the first `n` are folded. -/
def folded : Sent → Nat → Sent
  | [], _ => []
  | p :: rest, n =>
    if n = 0 then p :: rest
    else if n < p.length then p.drop n :: rest
    else folded rest (n - p.length)

/-- A page answer naming the head of `log`. -/
def page (log : Log) (d : Dev) : Dev :=
  let to := versionOf log
  if to = d.v then d
  else
    let n := to.1 - d.v.1
    let w := d.work + work 1 n d.v d.text d.sent to
    match land 1 n d.v d.text d.sent to with
    | some (g, t) => { v := to, text := t, sent := folded d.sent g.length, reads := d.reads, work := w }
    | none =>
      { v := to, text := textOf log
        sent := (d.sent.map fun p => p.filter fun r => !took log r).filter fun p => !p.isEmpty
        reads := d.reads + 1, work := w }

def key (n : Nat) : Rec := ⟨n, 10 + n⟩

/-- The device's records of one pass, folded alone as sent. -/
def own (records : List Rec) : Took :=
  { index := 1, records, alone := true, sent := true, plain := true, put := [], draw := 0 }

/-- The other writer's record, folded alone as sent. -/
def other (n : Nat) : Took := { own [⟨100 + n, 100 + n⟩] with index := 2 }

/-- The rule this replaces, on the traced run: a push carrying two keystrokes folds to random
bits and the device reads its own text back. -/
theorem single_misses :
    (page (fold .single [] (own [key 1, key 2])) { sent := [[key 1, key 2]] }).reads = 1 := by
  decide

/-- Typing with pushes of one, two and three keystrokes: under the old rule two reads of his own
text, under this one none, six folds on the device for six keystrokes. -/
theorem single_reads :
    let a := fold .single [] (own [key 1])
    let b := fold .single a (own [key 2, key 3])
    let c := fold .single b (own [key 4, key 5, key 6])
    (page c (page b (page a
      { sent := [[key 1], [key 2, key 3], [key 4, key 5, key 6]] }))).reads = 2 := by
  decide

theorem run_typed :
    let a := fold .run [] (own [key 1])
    let b := fold .run a (own [key 2, key 3])
    let c := fold .run b (own [key 4, key 5, key 6])
    page c (page b (page a { sent := [[key 1], [key 2, key 3], [key 4, key 5, key 6]] })) =
      { v := versionOf c, text := [11, 12, 13, 14, 15, 16], sent := [], reads := 0, work := 6 } := by
  decide

/-- A push of three calls whose second is refused folds the first and third. Its page answer
before its own: the device still counts the second among its sent records, names no version, and
asks one read. Nothing is landed that the deployment did not fold. -/
theorem refused_before :
    let a := fold .run [] (own [key 1, key 3])
    page a { sent := [[key 1, key 2, key 3]] } =
      { v := versionOf a, text := [11, 13], sent := [[key 2]], reads := 1, work := 3 } := by decide

/-- The push's own answer first: the refused call's record is retracted, and the page lands the
other two with no read. -/
theorem refused_after :
    let a := fold .run [] (own [key 1, key 3])
    page a { sent := [[key 1, key 3]] } =
      { v := versionOf a, text := [11, 13], sent := [], reads := 0, work := 2 } := by decide

/-- The first call refused: the fold is keyed by the second record's seed. -/
theorem refused_first :
    let a := fold .run [] (own [key 2, key 3])
    (page a { sent := [[key 1, key 2, key 3]] }).reads = 1 ∧
      (page a { sent := [[key 2, key 3]] }).reads = 0 := by decide

/-- A second writer lands between two pushes. The page naming his fold is no version the device
issues: one read, as for any fold of another writer, and one fold tried, the next push's first
record, though more stand sent behind it. -/
theorem between_asks :
    let a := fold .run [] (own [key 1, key 2])
    let b := fold .run a (other 1)
    page b (page a { sent := [[key 1, key 2], [key 3], [key 4, key 5]] }) =
      { v := versionOf b, text := [11, 12, 101], sent := [[key 3], [key 4, key 5]], reads := 1
        work := 3 } := by
  decide

/-- The push after it folds from his version, and lands with no read. -/
theorem between_then :
    let a := fold .run [] (own [key 1, key 2])
    let b := fold .run a (other 1)
    let c := fold .run b (own [key 3])
    page c (page b (page a { sent := [[key 1, key 2], [key 3]] })) =
      { v := versionOf c, text := [11, 12, 101, 13], sent := [], reads := 1, work := 4 } := by
  decide

/-- One page answer covering his fold and the push after it: one read, and the record the read's
answer names folded is not sent again. -/
theorem between_skipped :
    let a := fold .run [] (own [key 1, key 2])
    let b := fold .run a (other 1)
    let c := fold .run b (own [key 3])
    page c (page a { sent := [[key 1, key 2], [key 3]] }) =
      { v := versionOf c, text := [11, 12, 101, 13], sent := [], reads := 1, work := 3 } := by
  decide

/-- One page answer covering two folds of one record each lands both. -/
theorem two_singles :
    let a := fold .run [] (own [key 1])
    let b := fold .run a (own [key 2])
    page b { sent := [[key 1], [key 2]] } =
      { v := versionOf b, text := [11, 12], sent := [], reads := 0, work := 2 } := by decide

/-- One page answer covering two folds, the earlier of a push of two records: the device knows
where that push ended, folds it whole and lands both, each record folded once. -/
theorem two_runs_land :
    let a := fold .run [] (own [key 1, key 2])
    let b := fold .run a (own [key 3])
    page b { sent := [[key 1, key 2], [key 3]] } =
      { v := versionOf b, text := [11, 12, 13], sent := [], reads := 0, work := 3 } := by decide

/-- The rule's limit: one push the deployment folded in two folds (two passes, or a prefix and
its resend), both covered by one page answer. The version between is one the device was never
told and its guess, the whole push, is wrong: one read. Paged apart, both land. -/
theorem split_asks :
    let a := fold .run [] (own [key 1])
    let b := fold .run a (own [key 2, key 3])
    page b { sent := [[key 1, key 2, key 3]] } =
        { v := versionOf b, text := [11, 12, 13], sent := [], reads := 1, work := 3 } ∧
      page b (page a { sent := [[key 1, key 2, key 3]] }) =
        { v := versionOf b, text := [11, 12, 13], sent := [], reads := 0, work := 3 } := by decide

/-- A record applied otherwise than its device sent it, or a fold that made a key map: random
bits, one read. -/
theorem corrected_asks :
    let a := fold .run [] { own [key 1, key 2] with sent := false, put := [11, 99] }
    page a { sent := [[key 1, key 2]] } =
      { v := versionOf a, text := [11, 99], sent := [], reads := 1, work := 2 } := by decide

/-- A record the fold itself judged retracted is logged in the run with no ops: the fold is not of
records as sent, whichever answer the device has by then, so random bits and one read. -/
theorem retracted_asks :
    let a := fold .run [] { own [key 1, key 2, key 3] with sent := false, put := [11, 13] }
    page a { sent := [[key 1, key 2, key 3]] } =
        { v := versionOf a, text := [11, 13], sent := [], reads := 1, work := 3 } ∧
      (page a { sent := [[key 1, key 3]] }).reads = 1 := by decide

theorem mapped_asks :
    (page (fold .run [] { own [key 1, key 2] with plain := false })
      { sent := [[key 1, key 2]] }).reads = 1 := by decide

end Embedded.Issued
