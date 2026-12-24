/-!
docs/spec/fields/log.yaml, Prepared; docs/spec/sync/push.yaml, Resent; principles.Authorization: what a
push's answer tells of the texts its record holds. The application's run on the arguments as they were
sent decides: a text is prepared, handed or spoken of only once a run has written it, and a run handed the
head's text of a field is believed only where it wrote every field it was so handed.

A text its caller may not read enters a push in one way, what the head makes of the ops sent (`Prep`).
What the application itself reads of the deployment is inside `App`, and is its own to disclose.
-/

namespace Embedded.Told

abbrev Field := Nat

/-- What the head makes of the ops a record sent for a field. -/
inductive Prep (T : Type) where
  | fits (merged : T)
  | rekey
  | refused (why : Nat)
deriving DecidableEq

/-- One run of the application's handler: its error, or its value and the fields it wrote. -/
inductive Run where
  | threw (error : Nat)
  | returned (value : Nat) (wrote : Field → Bool)

/-- The handler over its other arguments and its texts, at one state of the deployment. -/
abbrev App (T : Type) := Nat → (Field → T) → Run

/-- What a record asks of its push, on its device's word alone: a run handed the head's text of the
fields of `on`, none on its first push, or the check of a run that was not believed. -/
inductive Turn where
  | hand (on : List Field)
  | check
deriving DecidableEq

structure Push (T : Type) where
  turn : Turn
  args : Nat
  held : List Field
  sent : Field → T
  /-- The ops, as whatever a changed client may spell. -/
  ops : Nat

/-- What the head makes of any push's ops. -/
abbrev Head (T : Type) := Push T → Field → Prep T

inductive Answer where
  | error (error : Nat)
  /-- Filed: the handler's value, and each held field applied or retracted. -/
  | filed (value : Nat) (verdicts : List Bool)
  | stale
  /-- `stale`, naming the turn the record is sent again in. -/
  | again (turn : Turn)
  | rekey
  | refused (why : Nat)
deriving DecidableEq

structure Out (T : Type) where
  answer : Answer
  /-- The fields the filed run wrote and the texts it was handed. -/
  lands : Option ((Field → Bool) × (Field → T)) := none
  runs : Nat

variable {T : Type} [DecidableEq T]

/-- The texts a run is handed: the head's for the fields of `on`, the record's own for the rest. -/
def hand (p : Push T) (h : Field → Prep T) (on : List Field) (f : Field) : T :=
  if f ∈ on then match h f with
    | .fits merged => merged
    | _ => p.sent f
  else p.sent f

/-- The fields a run wrote whose text is not the one it was handed. -/
def owed (p : Push T) (h : Field → Prep T) (on : List Field) (wrote : Field → Bool) : List Field :=
  p.held.filter fun f => wrote f && !(h f == .fits (hand p h on f))

/-- The first field whose ops the head does not take. -/
def unfit (h : Field → Prep T) : List Field → Option Answer
  | [] => none
  | f :: rest => match h f with
    | .fits _ => unfit h rest
    | .rekey => some .rekey
    | .refused why => some (.refused why)

def file (p : Push T) (h : Field → Prep T) (on : List Field) (v : Nat) (w : Field → Bool)
    (runs : Nat) : Out T :=
  ⟨.filed v (p.held.map w), some (w, hand p h on), runs⟩

/-- The check: runs in one push from the arguments as sent, each handed the head's text of the fields a
run before it wrote, so the first proves at the push's own snapshot what its caller may write.
`fuel` is the fields left to hand. -/
def settle (app : App T) (p : Push T) (h : Field → Prep T) : Nat → List Field → Nat → Out T
  | fuel, on, runs =>
    match app p.args (hand p h on) with
    | .threw e => ⟨.error e, none, runs + 1⟩
    | .returned v w =>
      match owed p h on w with
      | [] => file p h on v w (runs + 1)
      | o => match unfit h o, fuel with
        | some told, _ => ⟨told, none, runs + 1⟩
        | none, 0 => ⟨.stale, none, runs + 1⟩
        | none, fuel + 1 => settle app p h fuel (o ++ on) (runs + 1)

/-- The fields a record is handed next: those it was, and every held one this run wrote. -/
def more (p : Push T) (on : List Field) (w : Field → Bool) : List Field := on ++ p.held.filter w

/-- One run, handed the head's text of `on`. Where it was handed any, it is believed only if it wrote
them all; whatever else it did, an error and a limit passed included, is answered alike. -/
def handed (app : App T) (p : Push T) (h : Field → Prep T) (on : List Field) : Out T :=
  match app p.args (hand p h on) with
  | .threw e => ⟨if on = [] then .error e else .again .check, none, 1⟩
  | .returned v w =>
    if on.all w && on.all (p.held.contains ·) then
      match owed p h on w with
      | [] => file p h on v w 1
      | o => ⟨(unfit h o).getD (.again (.hand (more p on w))), none, 1⟩
    else ⟨.again .check, none, 1⟩

def push (app : App T) (head : Head T) (p : Push T) : Out T :=
  match p.turn with
  | .hand on => handed app p (head p) on
  | .check => settle app p (head p) p.held.length [] 0

/-! ## What is told -/

/-- The application writes none of `H` for this caller, whatever he sends. -/
def Barred (app : App T) (H : Field → Prop) : Prop :=
  ∀ args texts v w, app args texts = .returned v w → ∀ f, H f → w f = false

/-- Two deployments alike but for the fields of `H`. -/
def Twins (H : Field → Prop) (a b : Head T) : Prop := ∀ p f, ¬ H f → a p f = b p f

omit [DecidableEq T] in
theorem hand_eq {H : Field → Prop} {p : Push T} {a b : Field → Prep T} {on : List Field}
    (same : ∀ f, ¬ H f → a f = b f) (off : ∀ f ∈ on, ¬ H f) : hand p a on = hand p b on := by
  funext f
  by_cases m : f ∈ on
  · simp [hand, m, same f (off f m)]
  · simp [hand, m]

theorem owed_eq {H : Field → Prop} {p : Push T} {a b : Field → Prep T} {on : List Field}
    {w : Field → Bool} (same : ∀ f, ¬ H f → a f = b f) (off : ∀ f ∈ on, ¬ H f)
    (unwritten : ∀ f, H f → w f = false) : owed p a on w = owed p b on w := by
  unfold owed
  rw [hand_eq same off]
  apply List.filter_congr
  intro f _
  by_cases hf : H f
  · simp [unwritten f hf]
  · rw [same f hf]

theorem owed_off {H : Field → Prop} {p : Push T} {a : Field → Prep T} {on : List Field}
    {w : Field → Bool} (unwritten : ∀ f, H f → w f = false) : ∀ f ∈ owed p a on w, ¬ H f := by
  intro f m hf
  simp [owed, unwritten f hf] at m

omit [DecidableEq T] in
theorem unfit_eq {H : Field → Prop} {a b : Field → Prep T} (same : ∀ f, ¬ H f → a f = b f) :
    ∀ o : List Field, (∀ f ∈ o, ¬ H f) → unfit a o = unfit b o
  | [], _ => rfl
  | f :: rest, off => by
    have eq := same f (off f (by simp))
    simp only [unfit, eq]
    split <;> simp_all [unfit_eq same rest fun g m => off g (by simp [m])]

theorem settle_untold {H : Field → Prop} {app : App T} (barred : Barred app H) {p : Push T}
    {a b : Field → Prep T} (same : ∀ f, ¬ H f → a f = b f) :
    ∀ fuel on runs, (∀ f ∈ on, ¬ H f) → settle app p a fuel on runs = settle app p b fuel on runs := by
  intro fuel
  induction fuel with
  | zero =>
    intro on runs off
    unfold settle
    rw [hand_eq same off]
    cases run : app p.args (hand p b on) with
    | threw e => rfl
    | returned v w =>
      have un := barred _ _ _ _ run
      have u := unfit_eq same _ (owed_off (a := b) (on := on) (p := p) un)
      simp only [owed_eq same off un, file, hand_eq same off]
      cases o : owed p b on w with
      | nil => rfl
      | cons f rest => rw [o] at u; simp only [u]; cases unfit b (f :: rest) <;> rfl
  | succ n ih =>
    intro on runs off
    unfold settle
    rw [hand_eq same off]
    cases run : app p.args (hand p b on) with
    | threw e => rfl
    | returned v w =>
      have un := barred _ _ _ _ run
      have o := owed_off (a := b) (on := on) (p := p) un
      have u := unfit_eq same _ o
      simp only [owed_eq same off un, file, hand_eq same off]
      cases eq : owed p b on w with
      | nil => rfl
      | cons f rest =>
        rw [eq] at u o
        simp only [u]
        cases unfit b (f :: rest) with
        | some told => rfl
        | none =>
          exact ih _ _ fun g m => (List.mem_append.mp m).elim (o g) (off g)

theorem handed_untold {H : Field → Prop} {app : App T} (barred : Barred app H) {p : Push T}
    {a b : Field → Prep T} (same : ∀ f, ¬ H f → a f = b f) (on : List Field) :
    (handed app p a on).answer = (handed app p b on).answer := by
  by_cases any : ∃ f ∈ on, H f
  · obtain ⟨f, m, hf⟩ := any
    have down : ∀ h : Field → Prep T, (handed app p h on).answer = .again .check := by
      intro h
      unfold handed
      cases run : app p.args (hand p h on) with
      | threw e => simp [List.ne_nil_of_mem m]
      | returned v w =>
        have : on.all w = false := by
          rw [List.all_eq_false]; exact ⟨f, m, by simp [barred _ _ _ _ run f hf]⟩
        simp [this]
    rw [down, down]
  · have off : ∀ f ∈ on, ¬ H f := fun f m hf => any ⟨f, m, hf⟩
    unfold handed
    rw [hand_eq same off]
    cases run : app p.args (hand p b on) with
    | threw e => rfl
    | returned v w =>
      have un := barred _ _ _ _ run
      have u := unfit_eq same _ (owed_off (a := b) (on := on) (p := p) un)
      simp only [owed_eq same off un, file, hand_eq same off]
      split
      · cases o : owed p b on w with
        | nil => rfl
        | cons f rest => rw [o] at u; simp only [u]
      · rfl

/-- **No leak.** To a caller the application lets write none of `H`, no push says anything of what
`H` holds: whatever ops he spells, and whatever turn he claims, so the turn needs no keeping by the
deployment. -/
theorem untold {H : Field → Prop} {app : App T} (barred : Barred app H) {a b : Head T}
    (twins : Twins H a b) (p : Push T) : (push app a p).answer = (push app b p).answer := by
  unfold push
  cases p.turn with
  | hand on => exact handed_untold barred (twins p) on
  | check => simp only [settle_untold barred (twins p) _ _ _ (by simp : ∀ f ∈ [], ¬ H f)]

/-- **However long he tries.** He chooses each push from every answer before it. -/
def talk (app : App T) (head : Head T) (next : List Answer → Push T) : Nat → List Answer
  | 0 => []
  | n + 1 =>
    let heard := talk app head next n
    (push app head (next heard)).answer :: heard

theorem talk_untold {H : Field → Prop} {app : App T} (barred : Barred app H) {a b : Head T}
    (twins : Twins H a b) (next : List Answer → Push T) :
    ∀ n, talk app a next n = talk app b next n
  | 0 => rfl
  | n + 1 => by simp only [talk, talk_untold barred twins next n, untold barred twins]

/-! ## What lands -/

theorem file_merged {p : Push T} {h : Field → Prep T} {on : List Field} {w : Field → Bool}
    (none_ : owed p h on w = []) : ∀ f ∈ p.held, w f = true → h f = .fits (hand p h on f) := by
  intro f m wf
  have := List.filter_eq_nil_iff.mp none_ f m
  simpa [wf] using this

theorem settle_merged {app : App T} {p : Push T} {h : Field → Prep T} :
    ∀ fuel on runs w texts, (settle app p h fuel on runs).lands = some (w, texts) →
      ∀ f ∈ p.held, w f = true → h f = .fits (texts f) := by
  have files : ∀ {on v w' runs w texts}, owed p h on w' = [] →
      (file p h on v w' runs).lands = some (w, texts) →
      ∀ f ∈ p.held, w f = true → h f = .fits (texts f) := by
    intro on v w' runs w texts none_ lands
    simp only [file, Option.some.injEq, Prod.mk.injEq] at lands
    obtain ⟨rfl, rfl⟩ := lands
    exact file_merged none_
  intro fuel
  induction fuel with
  | zero =>
    intro on runs w texts lands
    unfold settle at lands
    cases run : app p.args (hand p h on) with
    | threw e => simp [run] at lands
    | returned v w' =>
      simp only [run] at lands
      cases o : owed p h on w' with
      | nil => simp only [o] at lands; exact files o lands
      | cons f rest => simp only [o] at lands; cases u : unfit h (f :: rest) <;> simp [u] at lands
  | succ n ih =>
    intro on runs w texts lands
    unfold settle at lands
    cases run : app p.args (hand p h on) with
    | threw e => simp [run] at lands
    | returned v w' =>
      simp only [run] at lands
      cases o : owed p h on w' with
      | nil => simp only [o] at lands; exact files o lands
      | cons f rest =>
        simp only [o] at lands
        cases u : unfit h (f :: rest) with
        | some told => simp [u] at lands
        | none => simp only [u] at lands; exact ih _ _ _ _ lands

theorem handed_files {app : App T} {p : Push T} {h : Field → Prep T} {on : List Field}
    {w : Field → Bool} {texts : Field → T} (lands : (handed app p h on).lands = some (w, texts)) :
    ∀ f ∈ p.held, w f = true → h f = .fits (texts f) := by
  unfold handed at lands
  cases run : app p.args (hand p h on) with
  | threw e => simp [run] at lands
  | returned v w' =>
    simp only [run] at lands
    split at lands
    · cases o : owed p h on w' with
      | nil =>
        simp only [o, file, Option.some.injEq, Prod.mk.injEq] at lands
        obtain ⟨rfl, rfl⟩ := lands
        exact file_merged o
      | cons f rest => simp [o] at lands
    · simp at lands

/-- **Nothing is filed from an old text.** The run that lands was handed the head's text of every held
field it wrote, so what it computed of one, a count of its words, is the landed text's. -/
theorem lands_merged {app : App T} {head : Head T} {p : Push T} {w : Field → Bool}
    {texts : Field → T} (lands : (push app head p).lands = some (w, texts)) :
    ∀ f ∈ p.held, w f = true → head p f = .fits (texts f) := by
  unfold push at lands
  split at lands
  · exact handed_files lands
  · exact settle_merged _ _ _ _ _ lands

omit [DecidableEq T] in
theorem as_sent (p : Push T) (h : Field → Prep T) : hand p h [] = p.sent := by funext f; simp [hand]

/-- **As Convex.** A handler that refuses the arguments as sent refuses the write, in its words. -/
theorem refuses {app : App T} {head : Head T} {p : Push T} {e : Nat} (first : p.turn = .hand [])
    (threw : app p.args p.sent = .threw e) : (push app head p).answer = .error e := by
  simp [push, first, handed, as_sent, threw]

/-- A write nobody raced lands in its one run, as it was sent. -/
theorem unraced {app : App T} {head : Head T} {p : Push T} {v : Nat} {w : Field → Bool}
    (first : p.turn = .hand []) (ran : app p.args p.sent = .returned v w)
    (still : ∀ f ∈ p.held, w f = true → head p f = .fits (p.sent f)) :
    push app head p = ⟨.filed v (p.held.map w), some (w, p.sent), 1⟩ := by
  have : owed p (head p) [] w = [] := by
    unfold owed
    rw [List.filter_eq_nil_iff]
    intro f m
    cases wf : w f with
    | false => simp
    | true => simp [as_sent, still f m wf]
  simp [push, first, handed, as_sent, ran, this, file]

/-! ## Every record ends, and what it costs -/

omit [DecidableEq T] in
theorem unfit_stale {h : Field → Prep T} : ∀ o, unfit h o ≠ some .stale
  | [] => by simp [unfit]
  | f :: rest => by unfold unfit; split <;> simp [unfit_stale rest]

omit [DecidableEq T] in
theorem unfit_none {h : Field → Prep T} : ∀ {o : List Field}, unfit h o = none →
    ∀ f ∈ o, ∃ t, h f = .fits t
  | [], _, _, m => by simp at m
  | g :: rest, none_, f, m => by
    unfold unfit at none_
    split at none_
    · rename_i t eq
      rcases List.mem_cons.mp m with rfl | m
      · exact ⟨t, eq⟩
      · exact unfit_none none_ f m
    · simp at none_
    · simp at none_

/-- Held fields whose head's text no run was handed yet. -/
def left (p : Push T) (on : List Field) : Nat := (p.held.filter fun f => !(on.contains f)).length

theorem left_less {p : Push T} {h : Field → Prep T} {on : List Field} {w : Field → Bool}
    (some_ : owed p h on w ≠ []) (fit : unfit h (owed p h on w) = none) :
    left p (owed p h on w ++ on) < left p on := by
  obtain ⟨f, m⟩ := List.exists_mem_of_ne_nil _ some_
  obtain ⟨t, eq⟩ := unfit_none fit f m
  have mem := m
  simp only [owed, List.mem_filter, Bool.and_eq_true] at mem
  have fresh : f ∉ on := by
    intro o
    have := mem.2.2
    simp [hand, o, eq] at this
  have sub : (p.held.filter fun g => !((owed p h on w ++ on).contains g)) =
      ((p.held.filter fun g => !(on.contains g)).filter fun g => !((owed p h on w ++ on).contains g)) := by
    rw [List.filter_filter]
    apply List.filter_congr
    intro g _
    by_cases o : g ∈ on <;> simp [o]
  unfold left
  rw [sub]
  apply List.length_filter_lt_length_iff_exists.mpr
  exact ⟨f, by simp [mem.1, fresh], by simp [m]⟩

theorem settle_ends {app : App T} {p : Push T} {h : Field → Prep T} :
    ∀ fuel on runs, left p on ≤ fuel →
      (settle app p h fuel on runs).answer ≠ .stale ∧
      (settle app p h fuel on runs).runs ≤ runs + 1 + left p on := by
  intro fuel
  induction fuel with
  | zero =>
    intro on runs le
    unfold settle
    cases app p.args (hand p h on) with
    | threw e => simp
    | returned v w =>
      cases o : owed p h on w with
      | nil => simp only [o]; simp [file]
      | cons f rest =>
        cases u : unfit h (f :: rest) with
        | some told =>
          simp only [o, u]
          exact ⟨fun st => unfit_stale (h := h) (f :: rest) (by rw [u, st]), by omega⟩
        | none =>
          have := left_less (p := p) (h := h) (on := on) (w := w) (by simp [o]) (by rw [o]; exact u)
          omega
  | succ n ih =>
    intro on runs le
    unfold settle
    cases app p.args (hand p h on) with
    | threw e => simp
    | returned v w =>
      cases o : owed p h on w with
      | nil => simp only [o]; simp [file]
      | cons f rest =>
        cases u : unfit h (f :: rest) with
        | some told =>
          simp only [o, u]
          exact ⟨fun st => unfit_stale (h := h) (f :: rest) (by rw [u, st]), by omega⟩
        | none =>
          have less := left_less (p := p) (h := h) (on := on) (w := w) (by simp [o]) (by rw [o]; exact u)
          rw [o] at less
          have next := ih (f :: rest ++ on) (runs + 1) (by omega)
          simp only [o, u]
          exact ⟨next.1, by omega⟩

theorem check_ends {app : App T} {p : Push T} {h : Field → Prep T} :
    ∀ fuel on runs t, (settle app p h fuel on runs).answer ≠ .again t := by
  have un : ∀ o t, unfit h o ≠ some (.again t) := by
    intro o
    induction o with
    | nil => simp [unfit]
    | cons f rest ih => intro t; unfold unfit; split <;> simp [ih]
  intro fuel
  induction fuel with
  | zero =>
    intro on runs t
    unfold settle
    cases app p.args (hand p h on) with
    | threw e => simp
    | returned v w =>
      cases o : owed p h on w with
      | nil => simp only [o]; simp [file]
      | cons f rest =>
        cases u : unfit h (f :: rest) with
        | some told => simp only [o, u]; exact fun st => un (f :: rest) t (by rw [u, st])
        | none => simp only [o, u]; simp
  | succ n ih =>
    intro on runs t
    unfold settle
    cases app p.args (hand p h on) with
    | threw e => simp
    | returned v w =>
      cases o : owed p h on w with
      | nil => simp only [o]; simp [file]
      | cons f rest =>
        cases u : unfit h (f :: rest) with
        | some told => simp only [o, u]; exact fun st => un (f :: rest) t (by rw [u, st])
        | none => simp only [o, u]; exact ih _ _ t

/-- Pushes a turn has left: one a text not yet handed, its own, and the check. -/
def Turn.owes (p : Push T) : Turn → Nat
  | .hand on => left p on + 2
  | .check => 1

/-- **It ends.** Each answer that sends a record again leaves it fewer pushes, whatever anyone writes and
whatever the application decides meanwhile: at most two and one for each text it holds. -/
theorem ends {app : App T} {head : Head T} {p : Push T} {t : Turn}
    (again : (push app head p).answer = .again t) : t.owes p < p.turn.owes p := by
  unfold push at again
  cases turn : p.turn with
  | check => simp only [turn] at again; exact absurd again (check_ends _ _ _ _)
  | hand on =>
    simp only [turn] at again
    unfold handed at again
    cases run : app p.args (hand p (head p) on) with
    | threw e =>
      simp only [run] at again
      split at again
      · simp at again
      · simp only [Answer.again.injEq] at again; subst again; simp [Turn.owes]
    | returned v w =>
      simp only [run] at again
      split at again
      · cases o : owed p (head p) on w with
        | nil => simp [o, file] at again
        | cons f rest =>
          simp only [o] at again
          cases u : unfit (head p) (f :: rest) with
          | some told =>
            simp only [u, Option.getD_some] at again
            subst again
            exact absurd u (by
              have un : ∀ o t, unfit (head p) o ≠ some (.again t) := by
                intro o
                induction o with
                | nil => simp [unfit]
                | cons f rest ih => intro t; unfold unfit; split <;> simp [ih]
              exact un _ _)
          | none =>
            simp only [u, Option.getD_none, Answer.again.injEq] at again
            subst again
            simp only [Turn.owes]
            have less := left_less (p := p) (h := head p) (on := on) (w := w) (by simp [o]) (by rw [o]; exact u)
            have le : left p (more p on w) ≤ left p (owed p (head p) on w ++ on) := by
              unfold left
              simp only [← List.countP_eq_length_filter]
              apply List.countP_mono_left
              intro g m out
              simp only [more, Bool.not_eq_true', List.contains_eq_mem, List.mem_append, List.mem_filter,
                decide_eq_false_iff_not, not_or, not_and] at out ⊢
              exact ⟨fun x => by simp [owed, m] at x; exact out.2 m (by simp [x.1]), out.1⟩
            omega
      · simp only [Answer.again.injEq] at again; subst again; simp [Turn.owes]

omit [DecidableEq T] in
/-- **The names need no storing.** A device holds its record's turn in memory: one relaunched sends the
record as for the first time, is told the names again and has the whole of `ends` before it, two pushes and
one for each text. What it is told is `untold`'s whatever turn it takes. -/
theorem relaunched (p : Push T) : (Turn.hand []).owes p = p.held.length + 2 := by simp [Turn.owes, left]

/-- Every push but the check makes one run, so no rerun is counted against it. -/
theorem once {app : App T} {head : Head T} {p : Push T} {on : List Field} (turn : p.turn = .hand on) :
    (push app head p).runs = 1 := by
  simp only [push, turn, handed]
  cases app p.args (hand p (head p) on) with
  | threw e => rfl
  | returned v w =>
    simp only
    split
    · cases owed p (head p) on w <;> rfl
    · rfl

/-- The check makes at most one run and one for each text. -/
theorem check_runs {app : App T} {head : Head T} {p : Push T} (turn : p.turn = .check) :
    (push app head p).runs ≤ p.held.length + 1 := by
  have at_ : left p [] = p.held.length := by simp [left]
  have := (settle_ends (app := app) (p := p) (h := head p) p.held.length [] 0 (by omega)).2
  simp only [push, turn]
  omega

/-- Main's pushes, one run each, for a record that lands: two where any text it holds moved. -/
def pushesToday (head : Head T) (p : Push T) : Nat :=
  if p.held.any fun f => !(head p f == .fits (p.sent f)) then 2 else 1

/-- **A raced write that lands takes two pushes of one run, as on main**, however others type between
them: `now` is the head the second meets. The handler writes the same fields of any text and refuses
none, as an edit's does. -/
theorem raced {app : App T} {head now : Head T} {p : Push T} {w : Field → Bool} {v : (Field → T) → Nat}
    (first : p.turn = .hand []) (steady : ∀ texts, app p.args texts = .returned (v texts) w)
    (fit : ∀ q f, ∃ t, now q f = .fits t)
    (again : ∀ f ∈ owed p (head p) [] w, ∃ t, head p f = .fits t)
    (moved : owed p (head p) [] w ≠ []) :
    (push app head p).answer = .again (.hand (p.held.filter w)) ∧ (push app head p).runs = 1 ∧
    (push app now { p with turn := .hand (p.held.filter w) }).lands.isSome ∧
    (push app now { p with turn := .hand (p.held.filter w) }).runs = 1 ∧ pushesToday head p = 2 := by
  have un : ∀ o : List Field, (∀ f ∈ o, ∃ t, head p f = .fits t) → unfit (head p) o = none := by
    intro o
    induction o with
    | nil => intro; rfl
    | cons f rest ih =>
      intro all
      obtain ⟨t, eq⟩ := all f (by simp)
      simp only [unfit, eq]
      exact ih fun g m => all g (by simp [m])
  refine ⟨?_, once first, ?_, once rfl, ?_⟩
  · cases o : owed p (head p) [] w with
    | nil => exact absurd o moved
    | cons f rest =>
      have u := un _ again
      rw [o] at u
      simp [push, first, handed, steady, o, u, more]
  · have none_ : owed { p with turn := .hand (p.held.filter w) } (now { p with turn := .hand (p.held.filter w) })
        (p.held.filter w) w = [] := by
      unfold owed
      rw [List.filter_eq_nil_iff]
      intro f m
      obtain ⟨t, eq⟩ := fit { p with turn := .hand (p.held.filter w) } f
      cases wf : w f with
      | false => simp
      | true => simp only [] at m; simp [hand, m, wf, eq]
    have all : ∀ x ∈ p.held, w x = false ∨ x ∈ p.held := fun _ m => .inr m
    simp [push, handed, steady, none_, file]
    rw [ite_eq_left all]
    rfl
  · obtain ⟨f, m⟩ := List.exists_mem_of_ne_nil _ moved
    simp only [owed, List.mem_filter, as_sent, Bool.and_eq_true] at m
    have : (p.held.any fun f => !(head p f == .fits (p.sent f))) = true :=
      List.any_eq_true.mpr ⟨f, m.1, m.2.2⟩
    simp [pushesToday, this]

/-! ## Today's push, and the designs turned down

One note's text, its length standing for it. The caller is barred, and his handler checks the length of
the text it is handed first, as a handler checks its arguments. -/

def tooLong := 1
def notMember := 2

def member (args : Nat) (texts : Field → Nat) : Run :=
  if texts 0 > args then .threw tooLong else .threw notMember

theorem member_barred : Barred member fun _ => True := by
  intro args texts v w run
  unfold member at run
  split at run <;> simp at run

/-- He sent the 5 characters he saw and 3 of his own. -/
def his (turn : Turn) : Push Nat := ⟨turn, 8, [0], fun _ => 8, 0⟩
def sentFirst : Turn := .hand []
def sentAgain : Turn := .hand [0]
def quiet : Head Nat := fun _ _ => .fits 8
def typed : Head Nat := fun _ _ => .fits 14
def seededAgain : Head Nat := fun _ _ => .rekey

/-- Main's: the text is prepared and compared before the run's error is read, and a record that says it
was sent again is run on the head's text. -/
def today (app : App Nat) (head : Head Nat) (p : Push Nat) : Answer :=
  match unfit (head p) p.held with
  | some told => told
  | none =>
    if p.turn ≠ .hand [] then
      match app p.args (hand p (head p) p.held) with
      | .threw e => .error e
      | .returned v w => .filed v (p.held.map w)
    else if p.held.any fun f => !(head p f == .fits (p.sent f)) then .stale
    else match app p.args p.sent with
      | .threw e => .error e
      | .returned v w => .filed v (p.held.map w)

/-- `barred stale`, `barred outside`, `barred claimed`. -/
theorem today_tells :
    today member typed (his sentFirst) = .stale ∧ today member quiet (his sentFirst) = .error notMember ∧
    today member seededAgain (his sentFirst) = .rekey ∧
    today member typed (his sentAgain) = .error tooLong ∧
    today member quiet (his sentAgain) = .error notMember := by decide

/-- Running every record on the head's text, with no `stale`, tells its length. -/
def prepared (app : App Nat) (head : Head Nat) (p : Push Nat) : Answer :=
  match app p.args (hand p (head p) p.held) with
  | .threw e => .error e
  | .returned v w => .filed v (p.held.map w)

theorem prepared_tells :
    prepared member typed (his sentFirst) = .error tooLong ∧
    prepared member quiet (his sentFirst) = .error notMember := by decide

/-- A writer the application lets in, whose handler files the length of the text it was handed. -/
def counted (_ : Nat) (texts : Field → Nat) : Run := .returned (texts 0) fun _ => true

/-- Dropping the comparison files the length of a text that never stood. -/
theorem uncompared_wrong :
    counted 0 (his sentFirst).sent = .returned 8 (fun _ => true) ∧ typed (his sentFirst) 0 = .fits 14 :=
  ⟨rfl, rfl⟩

/-- Two texts, the second barred, and a first that is refused unless another's typing has reached it. -/
def both (_ : Nat) (texts : Field → Nat) : Run :=
  if texts 0 ≤ 8 then .threw tooLong else .returned 0 fun f => f == 0

/-- Handing every text at once and believing the run where it wrote each *moved* one tells whether the
second moved. -/
def movedOnly (app : App Nat) (head : Head Nat) (p : Push Nat) : Answer :=
  match app p.args (hand p (head p) p.held) with
  | .returned v w =>
    if p.held.all fun f => w f || head p f == .fits (p.sent f) then .filed v (p.held.map w)
    else (settle app p (head p) p.held.length [] 1).answer
  | .threw _ => (settle app p (head p) p.held.length [] 1).answer

def two (turn : Turn) : Push Nat := ⟨turn, 8, [0, 1], fun _ => 8, 0⟩
def firstMoved : Head Nat := fun _ f => if f = 0 then .fits 14 else .fits 8

theorem moved_only_tells :
    movedOnly both firstMoved (two (.hand [0, 1])) = .filed 0 [true, false] ∧
    movedOnly both typed (two (.hand [0, 1])) = .error tooLong ∧
    (push both firstMoved (two (.hand [0, 1]))).answer =
      (push both typed (two (.hand [0, 1]))).answer := by decide

/-! ## The check is the price of the rule

An edit that is a no-op once merged, two people deleting one word: its handler writes the text only where
it differs from the row's, 14. -/

def unlessSame (_ : Nat) (texts : Field → Nat) : Run :=
  .returned (texts 0) fun _ => texts 0 != 14

/-- A caller barred without a word, whose value his own argument decides. -/
def dropped (_ : Nat) (texts : Field → Nat) : Run := .returned (texts 0) fun _ => false

/-- Handed the head's text the two runs are one, so no push that makes that run alone can file the first
and tell the second nothing: a run on the arguments as sent must stand beside it. -/
theorem left_alike : ∀ again : Nat → Bool → Nat,
    (match unlessSame 0 (fun _ => 14) with | .returned v w => again v (w 0) | .threw e => e) =
    (match dropped 0 (fun _ => 14) with | .returned v w => again v (w 0) | .threw e => e) :=
  fun _ => rfl

/-- So such an edit, and one refused once merged, takes three pushes and four runs, main's two and two. -/
theorem left_costs :
    (push unlessSame typed (his sentFirst)).answer = .again (.hand [0]) ∧
    (push unlessSame typed (his sentAgain)).answer = .again .check ∧
    (push unlessSame typed (his .check)).answer = .filed 14 [false] ∧
    (push unlessSame typed (his .check)).runs = 2 := by decide

/-- **What the rule does not close.** A writer the application lets write a text no query shows him is
told that it moved, and handed what his handler makes of it. -/
theorem writer_told :
    (push counted typed (his sentFirst)).answer = .again (.hand [0]) ∧
    (push counted quiet (his sentFirst)).answer = .filed 8 [true] ∧
    (push counted typed (his sentAgain)).answer = .filed 14 [true] := by decide

/-! ## A text written outside over its log

Every state a device keys a record on is laid from one value: the log's first, or a value a write outside
Embedded left, laid over the state the log stood at. A record names that seed, exactly. -/

/-- A state of a field's log. A fold's nonce is drawn; a laid value's version is hashed from the state
under it and the value, so the deployment and every device holding both lay the same one. -/
inductive Ver where
  | first (value : Nat)
  | fold (under : Ver) (nonce : Nat)
  | laid (over : Ver) (value : Nat)
deriving DecidableEq

/-- The seed a state's records are keyed on (`seeded` in the control). -/
def Ver.seed : Ver → Ver
  | .fold under _ => under.seed
  | seed => seed

/-- A text: its log's state, the edits folded since that state's seed, and what a write outside left in
the row since the log's last fold. -/
structure Text where
  log : Ver
  edits : List Nat
  outside : Option Nat
deriving DecidableEq

/-- The state every reader takes the text as: the log's, or the outside value laid over it. -/
def Text.now (t : Text) : Ver := match t.outside with
  | none => t.log
  | some value => .laid t.log value

/-- What of `now`'s seed was typed over. -/
def Text.typed (t : Text) : List Nat := match t.outside with
  | none => t.edits
  | some _ => []

/-- A record typed on the state seeded at `on`: folded where that seed stands, and otherwise sent back to
be keyed again, with nothing written. The control names its seed, so the test reads nothing more. -/
def record (on : Ver) (edit nonce : Nat) (t : Text) : Option Text :=
  if on = t.now.seed then some ⟨.fold t.now nonce, t.typed ++ [edit], none⟩ else none

/-- A write outside Embedded; one back to the log's own text leaves the log standing (`same`). -/
def Text.write (t : Text) (value : Nat) (same : Bool) : Text :=
  { t with outside := if same then none else some value }

def records (on : Ver) : List (Nat × Nat) → Text → Option Text
  | [], t => some t
  | (edit, nonce) :: rest, t => (record on edit nonce t).bind (records on rest)

theorem record_stands {on : Ver} {edit nonce : Nat} {t t' : Text}
    (took : record on edit nonce t = some t') :
    t'.now.seed = t.now.seed ∧ t'.typed = t.typed ++ [edit] := by
  unfold record at took
  split at took
  · simp only [Option.some.injEq] at took
    subst took
    exact ⟨rfl, rfl⟩
  · simp at took

/-- **Every keystroke stays.** However many devices key on one state of a text, one written outside over
its log among them, all their records fold, in whatever order they come and with whatever folds between:
the first moves the log and the seed stands. -/
theorem all_stay (t : Text) : ∀ typed : List (Nat × Nat), ∃ t',
    records t.now.seed typed t = some t' ∧ t'.typed = t.typed ++ typed.map (·.1) := by
  have go : ∀ (typed : List (Nat × Nat)) (on : Ver) (t : Text), on = t.now.seed → ∃ t',
      records on typed t = some t' ∧ t'.typed = t.typed ++ typed.map (·.1) := by
    intro typed
    induction typed with
    | nil => intro on t _; exact ⟨t, rfl, by simp⟩
    | cons head rest ih =>
      intro on t stands
      have took : record on head.1 head.2 t =
          some ⟨.fold t.now head.2, t.typed ++ [head.1], none⟩ := by simp [record, stands]
      obtain ⟨t', ran, eq⟩ := ih on _ (stands.trans (record_stands took).1.symm)
      refine ⟨t', by simp [records, took, ran], ?_⟩
      rw [eq, (record_stands took).2]
      simp
  intro typed
  exact go typed _ t rfl

/-- **Nothing lands where it was not typed**: a record folds only on the seed it names. -/
theorem lands_keyed {on : Ver} {edit nonce : Nat} {t t' : Text}
    (took : record on edit nonce t = some t') : on = t.now.seed := by
  unfold record at took
  split at took
  · assumption
  · simp at took

/-- **What goes again lands.** A record whose seed no longer stands writes nothing, and keyed on the state
its device is then handed it folds: only another write from outside sends it back again. -/
theorem goes_again {on : Ver} {edit nonce : Nat} {t : Text} (moved : on ≠ t.now.seed) :
    record on edit nonce t = none ∧ (record t.now.seed edit nonce t).isSome := by
  simp [record, moved]

/-- Another write outside, over a log that folded or not, is another seed. -/
theorem written_again (t : Text) (value value' : Nat) (apart : value ≠ value') :
    (t.write value false).now.seed ≠ (t.write value' false).now.seed := by
  simp [Text.write, Text.now, Ver.seed, apart]

/-- The note both opened after the write outside: a log of two folds, and 8 left in the row. -/
def patched : Text := ⟨.fold (.fold (.first 5) 1) 2, [40, 41], some 8⟩

/-- The two-device case: both typed on what they opened, 60 and 61, before either's fold reached the other.
Both stay in either order, and with a third device's 50 between them; and where the row is written outside
again first, neither is written, both are keyed again on the new text and both stay on it. -/
theorem both_stay :
    let on := patched.now.seed
    (records on [(60, 3), (61, 4)] patched).map (·.typed) = some [60, 61] ∧
    (records on [(61, 3), (60, 4)] patched).map (·.typed) = some [61, 60] ∧
    (records on [(60, 3), (50, 4), (61, 5)] patched).map (·.typed) = some [60, 50, 61] ∧
    let again := patched.write 9 false
    record on 60 3 again = none ∧ record on 61 3 again = none ∧
    (records again.now.seed [(60, 3), (61, 4)] again).map (·.typed) = some [60, 61] := by decide

/-- Revision 8's follow handed no state, so each device laid the page's value as a log's first: no record
keyed so stands, his or hers, however often it is sent. Main's pushes answer it so too, for a device that
typed before its follow came. -/
theorem bare_never : record (.first 8) 60 3 patched = none ∧ record (.first 8) 61 4 patched = none ∧
    ∀ edit nonce, record (.first 8) edit nonce patched = none :=
  ⟨rfl, rfl, fun _ _ => rfl⟩

def Ver.counter : Ver → Nat
  | .first _ => 0
  | .fold under _ => under.counter + 1
  | .laid over _ => over.counter + 1

/-- Main's test of a record keyed at the version `at_`: its counter against the seed's alone. -/
def standsToday (at_ : Ver) (t : Text) : Bool :=
  !(at_.counter < t.now.seed.counter || (at_.counter == t.now.seed.counter && at_ != t.now.seed))

/-- A write outside taken back leaves no trace in the log, whose next fold counts and numbers as the
vanished state did: main folds a record of that state into a text it was never typed on. -/
theorem counted_wrong :
    let laid := patched.now
    let back := patched.write 5 true
    ∃ folded, record back.now.seed 50 7 back = some folded ∧
      standsToday laid folded = true ∧ record laid.seed 60 9 folded = none :=
  ⟨_, rfl, by decide, by decide⟩

/-! ## Follows

A former reader keeps the capability his last page handed him. The capability is sealed under the
deployment's epoch and seals whether the page's row bore its log's entry, both of which the page holds. A
follow judges the log against the capability, never the row's value. Where the page's value is not the
log's, it names the state that value is laid over, and the device lays the value its page returned. -/

/-- What a page seals of a field: the deployment's epoch, its snapshot, the digest of the value it returned
and whether the row bore its log's entry (docs/spec/fields/merge.yaml, Versioned). -/
structure Cap where
  epoch : Nat
  upTo : Nat
  digest : Nat
  entry : Bool
deriving DecidableEq

/-- A field's log: its state, the commit its first fold, or a later one, last wrote the row at, the digest
of what it rendered there, and the writers its dictionary names. A first fold is stamped though it leaves
the row as it stands. -/
structure Log where
  state : Ver
  at_ : Nat
  digest : Nat
  names : List Nat
deriving DecidableEq

/-- A field: the deployment's epoch, whether its row is there, its log, and the row's value and entry. A
value taken away is the empty value's digest. -/
structure Stored where
  epoch : Nat
  here : Bool
  log : Option Log
  row : Nat
  entry : Bool
deriving DecidableEq

def page (upTo : Nat) (now : Stored) : Cap := ⟨now.epoch, upTo, now.row, now.entry⟩

inductive Reply where
  /-- The log's state, with the index of each writer the follow named. -/
  | state (log : Log)
  /-- The page's value is laid over this state: its version, the number its documents count from and its
  writers, and none of its documents. -/
  | laid (over : Ver)
  /-- No log: the page's value is all there is, and the device seeds from it. -/
  | unstarted
  /-- The page that says more is on its way. -/
  | renew
  /-- Of another epoch: every capability the deployment handed is. -/
  | refused
deriving DecidableEq

/-- The answer once the text moved past the page: a page whose row bore no entry may not have known a log. -/
def Cap.moved (cap : Cap) : Reply := if cap.entry then .renew else .unstarted

/-- The rule within one epoch. -/
def judged (cap : Cap) (now : Stored) : Reply :=
  if now.here then match now.log with
    | none => .unstarted
    | some log =>
      if log.at_ ≤ cap.upTo then
        if log.digest = cap.digest then .state log else .laid log.state
      else cap.moved
  else cap.moved

def follow (cap : Cap) (now : Stored) : Reply :=
  if now.epoch = cap.epoch then judged cap now else .refused

/-- Main's, which compares the row's value first and seals no epoch. -/
def followToday (cap : Cap) (now : Stored) : Reply :=
  if now.row ≠ cap.digest then .renew else match now.log with
    | none => .unstarted
    | some log =>
      if log.at_ ≤ cap.upTo then if log.digest = now.row then .state log else .laid log.state else .renew

/-- What may come after a page's snapshot: a write outside Embedded, of the value and the entry both, a
removal among them; a fold, which commits past it, a removal through Embedded among them; the row deleted;
its log then collected; and the deployment's reset, which clears every log and moves the epoch. A live
row's log goes no other way: only a settle that finds no row folds a held field with no value
(docs/spec/fields/log.yaml, Collected). -/
inductive Next (cap : Cap) : Stored → Stored → Prop where
  | outside {epoch log row entry row' entry'} :
      Next cap ⟨epoch, true, log, row, entry⟩ ⟨epoch, true, log, row', entry'⟩
  | fold {epoch log log' row entry row' entry'} (past : cap.upTo < log'.at_) :
      Next cap ⟨epoch, true, log, row, entry⟩ ⟨epoch, true, some log', row', entry'⟩
  | deleted {now} : Next cap now { now with here := false }
  | collected {epoch log row entry} :
      Next cap ⟨epoch, false, log, row, entry⟩ ⟨epoch, false, none, row, entry⟩
  | reset {epoch epoch' here log row entry} (later : epoch < epoch') :
      Next cap ⟨epoch, here, log, row, entry⟩ ⟨epoch', here, none, row, entry⟩

inductive After (cap : Cap) (from_ : Stored) : Stored → Prop where
  | here : After cap from_ from_
  | next {now then_} (after : After cap from_ now) (step : Next cap now then_) :
      After cap from_ then_

/-- **A write outside Embedded tells a follow nothing**, a removal among them, of a text with a log or
without. -/
theorem outside_untold (cap : Cap) (epoch : Nat) (log : Option Log) (row row' : Nat)
    (entry entry' : Bool) :
    follow cap ⟨epoch, true, log, row', entry'⟩ = follow cap ⟨epoch, true, log, row, entry⟩ := rfl

theorem moved_told (cap : Cap) : cap.moved ≠ .refused := by
  unfold Cap.moved; split <;> simp

theorem judged_told (cap : Cap) (now : Stored) : judged cap now ≠ .refused := by
  have := moved_told cap
  simp only [judged]
  repeat' split
  all_goals first | exact this | simp

/-- **A refusal tells of the epoch alone**, never of the text. -/
theorem refused_epoch {cap : Cap} {now : Stored} :
    follow cap now = .refused ↔ now.epoch ≠ cap.epoch := by
  by_cases same : now.epoch = cap.epoch <;> simp [follow, same, judged_told]

theorem epoch_grows {cap : Cap} {now then_ : Stored} (next : Next cap now then_) :
    now.epoch ≤ then_.epoch := by
  cases next with
  | reset later => exact Nat.le_of_lt later
  | _ => exact Nat.le_refl _

/-- Within an epoch, each change after his page leaves a former reader's answer as it was or makes it the
one answer his page has for a text that moved. -/
theorem judged_step {cap : Cap} {now then_ : Stored} (next : Next cap now then_)
    (same : then_.epoch = now.epoch) :
    judged cap then_ = judged cap now ∨ judged cap then_ = cap.moved := by
  cases next with
  | outside => exact .inl rfl
  | fold past => right; simp [judged, Nat.not_le.mpr past]
  | deleted => right; simp [judged]
  | collected => right; simp [judged]
  | reset later => exact absurd same (Nat.ne_of_gt later)

/-- Whether a follow under the page can still answer of the log it showed. -/
def Shows (cap : Cap) (now : Stored) : Prop :=
  now.here = true ∧ ∃ log, now.log = some log ∧ log.at_ ≤ cap.upTo

/-- A log the page did not show never comes to be one it did. -/
theorem unshown_step {cap : Cap} {now then_ : Stored} (next : Next cap now then_)
    (unshown : ¬ Shows cap now) : ¬ Shows cap then_ := by
  rintro ⟨here, log, eq, le⟩
  cases next with
  | outside => exact unshown ⟨here, log, eq, le⟩
  | fold past =>
    simp only [Option.some.injEq] at eq
    subst eq
    exact absurd le (Nat.not_le.mpr past)
  | deleted => simp at here
  | collected => simp at here
  | reset later => simp at eq

/-- **Once, and never of a text whose page showed neither log nor entry.** While the epoch stands, whatever
is written after his page, a former reader hears his page's own answer or its one answer for a text that
moved, and once that, that for good; and where the page's row bore no entry and there was no log, he hears
one answer always. -/
theorem told_once {cap : Cap} {shown now : Stored} (after : After cap shown now)
    (stands : now.epoch = shown.epoch) :
    (judged cap now = judged cap shown ∨ judged cap now = cap.moved) ∧
    (∀ later, After cap now later → later.epoch = now.epoch → judged cap now = cap.moved →
      judged cap later = cap.moved) ∧
    (cap.entry = false → ¬ Shows cap shown → judged cap now = judged cap shown) := by
  have grows : ∀ {a b}, After cap a b → a.epoch ≤ b.epoch := by
    intro a b path
    induction path with
    | here => exact Nat.le_refl _
    | next _ step ih => exact Nat.le_trans ih (epoch_grows step)
  have moves : ∀ {a b}, After cap a b → b.epoch = a.epoch →
      judged cap b = judged cap a ∨ judged cap b = cap.moved := by
    intro a b path
    induction path with
    | here => intro _; exact .inl rfl
    | next path step ih =>
      intro same
      have mid := Nat.le_antisymm (same ▸ epoch_grows step) (grows path)
      rcases judged_step step (same.trans mid.symm) with eq | moved
      · rw [eq]; exact ih mid
      · exact .inr moved
  refine ⟨moves after stands, fun _ path same moved => (moves path same).elim (·.trans moved) id, ?_⟩
  intro bare unshown
  have hidden : ∀ {a b}, After cap a b → ¬ Shows cap a → ¬ Shows cap b := by
    intro a b path no
    induction path with
    | here => exact no
    | next _ step ih => exact unshown_step step ih
  have one : ∀ s, ¬ Shows cap s → judged cap s = .unstarted := by
    intro s no
    rcases s with ⟨_, here, log, _, _⟩
    cases here with
    | false => simp [judged, Cap.moved, bare]
    | true => cases log with
      | none => simp [judged]
      | some log =>
        have : ¬ log.at_ ≤ cap.upTo := fun le => no ⟨rfl, log, rfl, le⟩
        simp [judged, Cap.moved, bare, this]
  rw [one _ unshown, one _ (hidden after unshown)]

/-- **A reader is served.** Under the capability of a page run now, a follow answers the log's state where
the page's value is the log's, the state that value is laid over where a write outside left another, and
that there is no log where there is none. -/
theorem reader_served {now : Stored} {upTo : Nat} (here : now.here = true)
    (seen : ∀ log, now.log = some log → log.at_ ≤ upTo) :
    follow (page upTo now) now = match now.log with
      | some log => if log.digest = now.row then .state log else .laid log.state
      | none => .unstarted := by
  rcases now with ⟨epoch, h, log, row, entry⟩
  cases here
  cases log with
  | none => simp [follow, judged, page]
  | some log =>
    have := seen log rfl
    simp only [follow, judged, page, ite_true, this]
    rfl

/-- **No reader waits on a page that never comes**: `renew` is answered only under a page the row has moved
past, whose rerun hands the next capability. -/
theorem renew_ends {now : Stored} {upTo : Nat} (here : now.here = true)
    (seen : ∀ log, now.log = some log → log.at_ ≤ upTo) :
    follow (page upTo now) now ≠ .renew := by
  rw [reader_served here seen]
  split
  · split <;> simp
  · simp

/-- The seed a device keys its records on, holding its page's value and the follow's reply. -/
def Reply.seed (value : Nat) : Reply → Option Ver
  | .state log => some log.state.seed
  | .laid over => some (Ver.laid over value)
  | .unstarted => some (.first value)
  | _ => none

/-- **The device's seed is the deployment's**: a page and a follow of a text whose row a write outside left
at `value`, or let stand, key the device on the state a push of its record judges it by. So `all_stay` is
every reader's who follows after the write. -/
theorem follow_keys {t : Text} {log : Log} {upTo epoch : Nat} {entry : Bool} (state : log.state = t.log)
    (seen : log.at_ ≤ upTo) (row : Nat)
    (left : t.outside = if log.digest = row then none else some row) :
    let now : Stored := ⟨epoch, true, some log, row, entry⟩
    (follow (page upTo now) now).seed row = some t.now.seed := by
  intro now
  rw [reader_served rfl (by intro l eq; simp only [now, Option.some.injEq] at eq; subst eq; exact seen)]
  by_cases same : log.digest = row
  · simp [now, same, Reply.seed, Text.now, left, state]
  · simp [now, same, Reply.seed, Text.now, left, state, Ver.seed]

def deep : Ver := .fold (.first 5) 1

/-- E1's round 1 case, with no reset: an optional text folded, then unset outside or by a fold, then
written again. Its log stands throughout, each change is a `Next`, and he hears `renew` once for good; unset
outside with no fold before it he hears nothing until the text is written again. -/
theorem unset_told :
    let cap : Cap := ⟨0, 5, 8, true⟩
    let shown : Stored := ⟨0, true, some ⟨deep, 5, 8, []⟩, 8, true⟩
    let folded : Stored := ⟨0, true, some ⟨deep, 6, 9, []⟩, 9, true⟩
    let outside : Stored := ⟨0, true, some ⟨deep, 6, 9, []⟩, 0, true⟩
    let unset : Stored := ⟨0, true, some ⟨deep, 7, 0, []⟩, 0, true⟩
    let again : Stored := ⟨0, true, some ⟨deep, 9, 8, []⟩, 8, true⟩
    let bare : Stored := ⟨0, true, some ⟨deep, 5, 8, []⟩, 0, true⟩
    (Next cap shown folded ∧ Next cap folded outside ∧ Next cap outside again ∧
      [shown, folded, outside, again].map (follow cap) =
        [.state ⟨deep, 5, 8, []⟩, .renew, .renew, .renew]) ∧
    (Next cap folded unset ∧ Next cap unset again ∧
      [shown, folded, unset, again].map (follow cap) =
        [.state ⟨deep, 5, 8, []⟩, .renew, .renew, .renew]) ∧
    (Next cap shown bare ∧ Next cap bare again ∧
      [shown, bare, again].map (follow cap) =
        [.state ⟨deep, 5, 8, []⟩, .state ⟨deep, 5, 8, []⟩, .renew]) :=
  ⟨⟨.fold (by decide), .outside, .fold (by decide), by decide⟩,
    ⟨.fold (by decide), .fold (by decide), by decide⟩, .outside, .fold (by decide), by decide⟩

/-- Main's follow tells him of each write outside and back, with a log as without. -/
theorem follow_tells :
    [(⟨0, true, some ⟨deep, 5, 8, []⟩, 8, true⟩ : Stored), ⟨0, true, some ⟨deep, 5, 8, []⟩, 14, true⟩,
        ⟨0, true, some ⟨deep, 5, 8, []⟩, 8, true⟩].map (followToday ⟨0, 5, 8, true⟩) =
      [.state ⟨deep, 5, 8, []⟩, .renew, .state ⟨deep, 5, 8, []⟩] ∧
    [(⟨0, true, none, 8, false⟩ : Stored), ⟨0, true, none, 14, false⟩, ⟨0, true, none, 8, false⟩].map
        (followToday ⟨0, 5, 8, false⟩) = [.unstarted, .renew, .unstarted] := by decide

/-- The entry unsealed: a text with no log at his page tells him of its first record, and, once its row is
gone with its log, of that too. -/
def followUnsealed (cap : Cap) (now : Stored) : Reply := match now.log with
  | none => .unstarted
  | some log =>
    if log.at_ ≤ cap.upTo then if log.digest = cap.digest then .state log else .laid log.state
    else .renew

theorem unsealed_tells :
    [(⟨0, true, none, 8, false⟩ : Stored), ⟨0, true, some ⟨deep, 6, 9, []⟩, 9, true⟩,
        ⟨0, false, none, 9, true⟩].map (followUnsealed ⟨0, 5, 8, false⟩) =
      [.unstarted, .renew, .unstarted] := by decide

/-- A first fold left unstamped, as main leaves one that writes nothing to the row: it counts as before
every page, so a reader whose page showed no log hears of it, and hears again at the next. -/
theorem unstamped_tells :
    [(⟨0, true, none, 8, false⟩ : Stored), ⟨0, true, some ⟨deep, 0, 8, []⟩, 8, false⟩,
        ⟨0, true, some ⟨deep, 7, 9, []⟩, 9, true⟩].map (follow ⟨0, 5, 8, false⟩) =
      [.unstarted, .state ⟨deep, 0, 8, []⟩, .unstarted] := by decide

/-- The epoch unsealed (E1's round 2 FIX): the reset clears a live row's log, and a fold before it is told
apart from none, twice where it was told once; sealed, both are refused. -/
theorem unbound_tells :
    let cap : Cap := ⟨0, 5, 8, true⟩
    let folded : List Stored :=
      [⟨0, true, some ⟨deep, 6, 9, []⟩, 9, true⟩, ⟨1, true, none, 9, true⟩]
    folded.map (judged cap) = [.renew, .unstarted] ∧ folded.map (follow cap) = [.renew, .refused] := by
  decide

/-! ## A writer's status

A read of a writer's own standing names any writer and no capability. A device asks it only of its own
account's writers; the index of a room's writer comes with the follow that names it (`Log.names`). -/

/-- What the deployment holds of a writer: its account, and its standing in a field and its pushes. -/
structure Known where
  account : Nat
  standing : Nat
deriving DecidableEq

/-- The rule: another account's writer is answered as one the deployment never met. -/
def status (caller : Nat) (writer : Option Known) : Option Nat :=
  match writer with
  | some held => if held.account = caller then some held.standing else none
  | none => none

theorem status_untold {caller : Nat} {held : Known} (other : held.account ≠ caller) :
    status caller (some held) = status caller none := by simp [status, other]

theorem status_served {held : Known} : status held.account (some held) = some held.standing := by
  simp [status]

/-- Main's answers whoever asks. -/
theorem status_tells : (none : Option Known).map (·.standing) ≠
    (some (⟨1, 0⟩ : Known)).map (·.standing) := by decide

/-- The rule, on the pushes `today_tells` tells apart. -/
theorem rule_tells_none : ∀ turn ∈ [sentFirst, sentAgain, .check],
    (push member typed (his turn)).answer = (push member quiet (his turn)).answer ∧
    (push member seededAgain (his turn)).answer = (push member quiet (his turn)).answer := by decide

end Embedded.Told
