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
log's, it names the state that value is laid over, and the device lays the value its page returned.
`unstarted` told to a page whose row bore no entry, once its log has moved, still names the log's seed: only
a first fold over a row with no entry leaves the row alone, since a row that bears one and has no log counts
as written outside and is written again, so its page reruns; and that fold lays the row's value, which is
the page's. -/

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

/-! ## What a follow hands of a head's folds

The head keeps its folds as it did, for a restore reads them to find where it was written
(docs/spec/mutations/revisions.yaml, Patch). A follow is answered folds from the head's follow floor on, the
oldest version past which no kept fold carries a character or a mark's value that a later one, or the fold
itself, took away; a device below it is answered the documents, as a first follow is. The floor is what the
kept folds say (`floor_handed`): an answer that checks the very folds it would hand hands the same.

A fold keeps the ops of its records as they were sent, as it did, and a bit that says whether each took
effect whole, under the keys the characters stand under (`fits`). One that did not is kept for a restore and
handed to no follow: an insert whose delete came ahead of it, a delete come ahead (docs/spec/sync/peers.yaml,
Ahead) or of a character already gone, a mark over one, an op keyed before a re-key, and any op that is no
insert, delete or mark, which this model has none of. Keys are compared across kept
folds alone: the field is a text or a rich text, whose re-key takes a document number, so it ends every kept
fold. A re-key of a text housed in an item of a list or a tree takes none, so a field of another kind is
answered the documents. A writer mints a key once, so no insert names one gone, which the fold, holding no
trace of a character taken, could not tell from absent. -/

/-- One op a fold applied to a text, over its characters' keys. -/
inductive Op where
  | insert (id char : Nat)
  | delete (id : Nat)
  /-- `none` takes the mark off. -/
  | mark (key : Nat) (value : Option Nat) (ids : List Nat)
deriving DecidableEq

/-- What a text holds at one key: nothing yet, nothing any more, or a character and its marks. -/
inductive Cell where
  | absent
  | gone
  | live (char : Nat) (marks : Nat → Option Nat)

def Cell.stands : Cell → Bool
  | .live _ _ => true
  | _ => false

def Op.act (id : Nat) : Op → Cell → Cell
  | .insert at_ char, .absent => if at_ = id then .live char fun _ => none else .absent
  | .delete at_, cell => if at_ = id then .gone else cell
  | .mark key value ids, .live char marks =>
    if id ∈ ids then .live char fun k => if k = key then value else marks k else .live char marks
  | _, cell => cell

abbrev Cells := Nat → Cell

def after (ops : List Op) (cells : Cells) : Cells := ops.foldl (fun at_ op id => op.act id (at_ id)) cells

@[simp] theorem after_nil (cells : Cells) : after [] cells = cells := rfl
@[simp] theorem after_cons (op : Op) (ops : List Op) (cells : Cells) :
    after (op :: ops) cells = after ops fun id => op.act id (cells id) := rfl
theorem after_append (a b : List Op) (cells : Cells) : after (a ++ b) cells = after b (after a cells) := by
  simp [after]

def deletes (ops : List Op) (id : Nat) : Bool := ops.any fun | .delete at_ => at_ = id | _ => false

def marks (ops : List Op) (key id : Nat) : Bool :=
  ops.any fun | .mark k _ ids => k = key ∧ id ∈ ids | _ => false

/-- Whether what `op` put is still there once `later` were applied after it: its character, or its mark's
value on one character at least. -/
def Op.left (later : List Op) : Op → Bool
  | .insert id _ => !deletes later id
  | .delete _ => true
  | .mark key _ ids => ids.any fun id => !(deletes later id || marks later key id)

/-- Whether no op took what one before it put. -/
def whole : List Op → Bool
  | [] => true
  | op :: later => op.left later && whole later

/-- Each op took effect whole: an insert put a new character, a delete and a mark met only characters that
stood. -/
def Took (cells : Cells) : List Op → Prop
  | [] => True
  | op :: later =>
    (match op with
      | .insert id _ => cells id = .absent
      | .delete id => (cells id).stands = true
      | .mark _ _ ids => ids ≠ [] ∧ ∀ id ∈ ids, (cells id).stands = true) ∧
      Took (fun id => op.act id (cells id)) later

theorem took_append {cells : Cells} (a b : List Op) :
    Took cells (a ++ b) ↔ Took cells a ∧ Took (after a cells) b := by
  induction a generalizing cells with
  | nil => simp [Took]
  | cons op a ih => simp [Took, ih, and_assoc]

/-- `Took`, as a fold decides it over the characters it holds. -/
def Op.fits (cells : Cells) : Op → Bool
  | .insert id _ => match cells id with
    | .absent => true
    | _ => false
  | .delete id => (cells id).stands
  | .mark _ _ ids => !ids.isEmpty && ids.all fun id => (cells id).stands

def fits (cells : Cells) : List Op → Bool
  | [] => true
  | op :: later => op.fits cells && fits (fun id => op.act id (cells id)) later

theorem fits_took {cells : Cells} {ops : List Op} (all : fits cells ops = true) : Took cells ops := by
  induction ops generalizing cells with
  | nil => trivial
  | cons op later ih =>
    simp only [fits, Bool.and_eq_true] at all
    refine ⟨?_, ih all.2⟩
    have now := all.1
    cases op with
    | insert id char =>
      simp only [Op.fits] at now
      split at now
      · assumption
      · cases now
    | delete id => exact now
    | mark key value ids =>
      simp only [Op.fits, Bool.and_eq_true, Bool.not_eq_true', List.isEmpty_eq_false_iff, List.all_eq_true] at now
      exact now

theorem whole_last {a b : List Op} (all : whole (a ++ b) = true) : whole b = true := by
  induction a with
  | nil => exact all
  | cons op a ih => simp only [List.cons_append, whole, Bool.and_eq_true] at all; exact ih all.2

/-- What a follow hands a device the folds of `behind` past its version, `none` standing for one that is never
handed: the folds, or nothing, and the device reads the documents. -/
def handed_folds (behind : List (Option (List Op))) : Option (List (List Op)) :=
  match behind with
  | [] => some []
  | none :: _ => none
  | some fold :: later =>
    match handed_folds later with
    | some rest => if whole (fold :: rest).flatten then some (fold :: rest) else none
    | none => none

theorem handed_same {behind : List (Option (List Op))} {folds : List (List Op)}
    (eq : handed_folds behind = some folds) : behind = folds.map some ∧ whole folds.flatten = true := by
  induction behind generalizing folds with
  | nil => simp only [handed_folds, Option.some.injEq] at eq; subst eq; exact ⟨rfl, rfl⟩
  | cons fold later ih =>
    cases fold with
    | none => simp [handed_folds] at eq
    | some fold =>
      simp only [handed_folds] at eq
      split at eq
      · rename_i rest past
        split at eq
        · rename_i all
          cases eq
          exact ⟨by rw [(ih past).1]; rfl, all⟩
        · cases eq
      · cases eq

/-- **A device nearer the head is handed its folds wherever one farther is.** -/
theorem nearer_handed {before behind : List (Option (List Op))} {folds : List (List Op)}
    (eq : handed_folds (before ++ behind) = some folds) : ∃ last, handed_folds behind = some last := by
  induction before generalizing folds with
  | nil => exact ⟨folds, eq⟩
  | cons fold before ih =>
    cases fold with
    | none => simp [handed_folds] at eq
    | some fold =>
      simp only [List.cons_append, handed_folds] at eq
      split at eq
      · rename_i rest past; exact ih past
      · cases eq

/-- **A device one fold behind never reads the documents** for what that fold took from those before it. -/
theorem one_behind {fold : List Op} (stands : whole fold = true) :
    handed_folds [some fold] = some [fold] := by simp [handed_folds, stands]

/-- A character no later op deletes stands, its other marks aside. -/
theorem stands_on {id char : Nat} {ops : List Op} {cells : Cells} {m : Nat → Option Nat}
    (at_ : cells id = .live char m) (here : deletes ops id = false) :
    ∃ m', after ops cells id = .live char m' ∧ ∀ key, marks ops key id = false → m' key = m key := by
  induction ops generalizing cells m with
  | nil => exact ⟨m, at_, fun _ _ => rfl⟩
  | cons op ops ih =>
    have rest : deletes ops id = false := by
      simp only [deletes, List.any_cons, Bool.or_eq_false_iff] at here ⊢; exact here.2
    cases op with
    | insert j c =>
      obtain ⟨m', eq, same⟩ := ih (cells := fun i => Op.act i (.insert j c) (cells i)) (m := m)
        (by simp [Op.act, at_]) rest
      exact ⟨m', eq, fun k h => same k (by simpa [marks] using h)⟩
    | delete j =>
      have apart : j ≠ id := by rintro rfl; simp [deletes] at here
      obtain ⟨m', eq, same⟩ := ih (cells := fun i => Op.act i (.delete j) (cells i)) (m := m)
        (by simp [Op.act, at_, apart]) rest
      exact ⟨m', eq, fun k h => same k (by simpa [marks] using h)⟩
    | mark key value ids =>
      by_cases met : id ∈ ids
      · obtain ⟨m', eq, same⟩ := ih (cells := fun i => Op.act i (.mark key value ids) (cells i))
          (m := fun k => if k = key then value else m k) (by simp [Op.act, at_, met]) rest
        refine ⟨m', eq, fun k h => ?_⟩
        have : k ≠ key ∧ marks ops k id = false := by
          simp only [marks, List.any_cons, Bool.or_eq_false_iff] at h ⊢
          exact ⟨by rintro rfl; simp [met] at h, h.2⟩
        rw [same k this.2]; simp [this.1]
      · obtain ⟨m', eq, same⟩ := ih (cells := fun i => Op.act i (.mark key value ids) (cells i)) (m := m)
          (by simp [Op.act, at_, met]) rest
        exact ⟨m', eq, fun k h => same k (by simpa [marks, met] using h)⟩

/-- What an op tells, between the text a device holds and the text now: a character or a mark's value that
stands now, and, of what it takes or marks, only characters that stand now or that the device holds. -/
def Op.tells (held now : Cells) : Op → Prop
  | .insert id char => ∃ m, now id = .live char m
  | .delete id => (held id).stands = true
  | .mark key value ids =>
    (∃ id ∈ ids, ∃ char m, now id = .live char m ∧ m key = value) ∧
      ∀ id ∈ ids, (held id).stands = true ∨ (now id).stands = true

theorem marked_stands (key : Nat) (value : Option Nat) (ids : List Nat) (id : Nat) (cell : Cell) :
    (Op.act id (.mark key value ids) cell).stands = cell.stands := by
  cases cell <;> simp only [Op.act]
  split <;> rfl

theorem gone_stays {id : Nat} (ops : List Op) {cells : Cells} (gone : cells id = .gone) :
    after ops cells id = .gone := by
  induction ops generalizing cells with
  | nil => exact gone
  | cons op ops ih => exact ih (by cases op <;> simp [Op.act, gone])

/-- A character a delete took does not stand. -/
theorem taken_gone {id : Nat} {ops : List Op} {cells : Cells} (mem : Op.delete id ∈ ops) :
    (after ops cells id).stands = false := by
  induction ops generalizing cells with
  | nil => simp at mem
  | cons op ops ih =>
    by_cases here : op = .delete id
    · subst here
      rw [after_cons, gone_stays ops (by simp [Op.act])]; rfl
    · exact ih ((List.mem_cons.mp mem).resolve_left (Ne.symm here))

theorem act_stands {op : Op} {id : Nat} {cell : Cell} (now : (op.act id cell).stands = true) :
    cell.stands = true ∨ ∃ char, op = .insert id char := by
  cases op with
  | insert at_ char =>
    cases cell with
    | absent =>
      by_cases here : at_ = id
      · exact .inr ⟨char, by rw [here]⟩
      · simp [Op.act, here, Cell.stands] at now
    | gone => simp [Op.act, Cell.stands] at now
    | live => exact .inl rfl
  | delete at_ =>
    by_cases here : at_ = id
    · simp [Op.act, here, Cell.stands] at now
    · exact .inl (by simpa [Op.act, here] using now)
  | mark key value ids => exact .inl (by rwa [marked_stands] at now)

theorem untouched {op : Op} {ops : List Op} {id : Nat} (whole_ : whole (op :: ops) = true)
    {char : Nat} (put : op = .insert id char) : deletes ops id = false := by
  subst put; simpa [whole, Op.left] using (Bool.and_eq_true_iff.mp whole_).1

/-- **A follow tells nothing the pages do not**: folds that took effect whole, none carrying what a later
one took, spell only what stands now, and name only characters that stand now or that the device holds. So
no answer says that a text was typed and deleted, nor where, how long, nor whose it was. -/
theorem follow_untold {held : Cells} {ops : List Op} (fits : Took held ops) (all : whole ops = true) :
    ∀ op ∈ ops, op.tells held (after ops held) := by
  induction ops generalizing held with
  | nil => simp
  | cons op later ih =>
    obtain ⟨now, rest⟩ := fits
    have past := (Bool.and_eq_true_iff.mp all).2
    have left := (Bool.and_eq_true_iff.mp all).1
    -- a character standing past `op` was held, or `op` put it and it stands to the end
    have back : ∀ id, (op.act id (held id)).stands = true →
        (held id).stands = true ∨ (after later (fun i => op.act i (held i)) id).stands = true := by
      intro id stood
      rcases act_stands stood with was | ⟨char, put⟩
      · exact .inl was
      · right
        cases at_ : op.act id (held id) with
        | absent => simp [at_, Cell.stands] at stood
        | gone => simp [at_, Cell.stands] at stood
        | live c m =>
          obtain ⟨m', eq, _⟩ := stands_on (cells := fun i => op.act i (held i)) at_ (untouched all put)
          simp [eq, Cell.stands]
    intro each mem
    rcases List.mem_cons.mp mem with rfl | mem
    · cases each with
      | delete id => exact now
      | insert id char =>
        have absent : held id = .absent := now
        obtain ⟨m, eq, _⟩ := stands_on (id := id) (char := char) (m := fun _ => none)
          (cells := fun i => Op.act i (.insert id char) (held i)) (by simp [Op.act, absent])
          (by simpa [Op.left] using left)
        exact ⟨m, eq⟩
      | mark key value ids =>
        refine ⟨?_, fun id mem => .inl (now.2 id mem)⟩
        simp only [Op.left, List.any_eq_true, Bool.not_eq_true', Bool.or_eq_false_iff] at left
        obtain ⟨id, met, free⟩ := left
        have stood := now.2 id met
        cases at_ : held id with
        | absent => simp [at_, Cell.stands] at stood
        | gone => simp [at_, Cell.stands] at stood
        | live char m =>
          obtain ⟨m', eq, same⟩ := stands_on (id := id) (char := char)
            (m := fun k => if k = key then value else m k)
            (cells := fun i => Op.act i (.mark key value ids) (held i)) (by simp [Op.act, at_, met]) free.1
          exact ⟨id, met, char, m', eq, by rw [same key free.2]; simp⟩
    · have told := ih rest past each mem
      cases each with
      | insert => exact told
      | delete id =>
        rcases back id told with was | stays
        · exact was
        · -- a delete's character does not stand once it ran and nothing put it back
          exact absurd stays (by rw [taken_gone mem]; simp)
      | mark key value ids =>
        refine ⟨told.1, fun id met => ?_⟩
        rcases told.2 id met with was | stays
        · exact back id was
        · exact .inr stays

/-- The follow floor, as how many of the oldest kept folds lie below it. -/
def follow_floor : List (Option (List Op)) → Nat
  | [] => 0
  | fold :: later => if (handed_folds (fold :: later)).isSome then 0 else follow_floor later + 1

/-- **The floor and the check are one rule**: a device is handed its folds just where it is not below the
floor. -/
theorem floor_handed (folds : List (Option (List Op))) (n : Nat) :
    (handed_folds (folds.drop n)).isSome = true ↔ follow_floor folds ≤ n := by
  induction folds generalizing n with
  | nil => simp [follow_floor, handed_folds]
  | cons fold later ih =>
    by_cases all : (handed_folds (fold :: later)).isSome = true
    · have zero : follow_floor (fold :: later) = 0 := by rw [follow_floor, ite_eq_left all]
      obtain ⟨got, eq⟩ := Option.isSome_iff_exists.mp all
      rw [← List.take_append_drop n (fold :: later)] at eq
      obtain ⟨last, near⟩ := nearer_handed eq
      simp [zero, near]
    · have up : follow_floor (fold :: later) = follow_floor later + 1 := by rw [follow_floor, ite_eq_right all]
      cases n with
      | zero => simp only [List.drop_zero, up]; exact ⟨fun h => absurd h all, fun h => absurd h (by omega)⟩
      | succ n => rw [List.drop_succ_cons, ih, up]; omega

/-- One fold a head keeps: the documents and the text it met, which the head does not hold, the ops of its
records, and whether each took effect whole. -/
structure Met (D : Type) where
  docs : D
  cells : Cells
  ops : List Op
  open_ : Bool

def Met.told {D : Type} (met : Met D) : Option (List Op) := if met.open_ then some met.ops else none

structure Kept (D : Type) where
  docs : D
  cells : Cells
  folds : List (Met D)

/-- One fold of `ops` over the head, `apply` being the fold's own work on the documents. -/
def Kept.fold {D : Type} (apply : D → List Op → D) (head : Kept D) (ops : List Op) : Kept D :=
  ⟨apply head.docs ops, after ops head.cells, head.folds ++ [⟨head.docs, head.cells, ops, fits head.cells ops⟩]⟩

/-- Each fold leads from what it met to what the next one met, the last to the head, and one a follow may be
handed took effect whole. -/
def Leads {D : Type} (apply : D → List Op → D) : List (Met D) → D → Cells → Prop
  | [], _, _ => True
  | met :: later, docs, cells =>
    ((met.open_ = true → Took met.cells met.ops) ∧
      (later.head?.map (·.docs)).getD docs = apply met.docs met.ops ∧
      (later.head?.map (·.cells)).getD cells = after met.ops met.cells) ∧ Leads apply later docs cells

def Kept.Sound {D : Type} (apply : D → List Op → D) (head : Kept D) : Prop :=
  Leads apply head.folds head.docs head.cells

theorem leads_on {D : Type} {apply : D → List Op → D} {folds : List (Met D)} {last : Met D} {docs : D}
    {cells : Cells} (sound : Leads apply folds last.docs last.cells) (here : Leads apply [last] docs cells) :
    Leads apply (folds ++ [last]) docs cells := by
  induction folds with
  | nil => exact here
  | cons met later ih =>
    refine ⟨?_, ih sound.2⟩
    have := sound.1
    cases later <;> simpa using this

theorem fold_sound {D : Type} (apply : D → List Op → D) {head : Kept D} (sound : head.Sound apply)
    (ops : List Op) : (head.fold apply ops).Sound apply := by
  exact leads_on (last := ⟨head.docs, head.cells, ops, fits head.cells ops⟩) sound
    ⟨⟨fits_took, rfl, rfl⟩, trivial⟩

theorem leads_from {D : Type} {apply : D → List Op → D} {before behind : List (Met D)} {docs : D}
    {cells : Cells} (sound : Leads apply (before ++ behind) docs cells) : Leads apply behind docs cells := by
  induction before with
  | nil => exact sound
  | cons _ _ ih => exact ih sound.2

/-- The text is what the kept folds made of what the oldest of them met, handed or not. -/
theorem leads_after {D : Type} {apply : D → List Op → D} {met : Met D} {behind : List (Met D)} {docs : D}
    {cells : Cells} (on : Leads apply (met :: behind) docs cells) :
    cells = after ((met :: behind).flatMap (·.ops)) met.cells := by
  induction behind generalizing met with
  | nil => simpa using on.1.2.2
  | cons next behind ih =>
    have here := on.1.2.2
    simp only [List.head?_cons, Option.map_some, Option.getD_some] at here
    rw [List.flatMap_cons, after_append, ← here]
    exact ih on.2

theorem told_open {D : Type} {met : Met D} {ops : List Op} (eq : met.told = some ops) :
    met.open_ = true ∧ met.ops = ops := by
  unfold Met.told at eq
  split at eq
  · rename_i open_; exact ⟨open_, Option.some.inj eq⟩
  · cases eq

/-- **Every reader of a head.** A device that holds the head as one kept fold met it, and is handed the folds
from there, lands on the deployment's own documents, whatever a document is, and is told nothing the pages do
not. -/
theorem follow_sound {D : Type} {apply : D → List Op → D} {head : Kept D} (sound : head.Sound apply)
    {before behind : List (Met D)} {met : Met D} (eq : head.folds = before ++ met :: behind)
    {folds : List (List Op)} (got : handed_folds ((met :: behind).map (·.told)) = some folds) :
    folds.foldl apply met.docs = head.docs ∧
    ∀ op ∈ folds.flatten, op.tells met.cells head.cells := by
  obtain ⟨same, all⟩ := handed_same got
  have on : Leads apply (met :: behind) head.docs head.cells := by
    unfold Kept.Sound at sound
    rw [eq] at sound
    exact leads_from sound
  have lands : folds.foldl apply met.docs = head.docs ∧ after folds.flatten met.cells = head.cells ∧
      Took met.cells folds.flatten := by
    clear eq sound got all
    generalize head.docs = docs at on ⊢
    generalize head.cells = cells at on ⊢
    induction behind generalizing met folds with
    | nil =>
      cases folds with
      | nil => simp at same
      | cons fold rest =>
        simp only [List.map_cons, List.map_nil, List.cons.injEq] at same
        obtain ⟨eq, none_⟩ := same
        cases rest with
        | cons => simp at none_
        | nil =>
          obtain ⟨open_, rfl⟩ := told_open eq
          obtain ⟨fits, docs_, cells_⟩ := on.1
          replace fits := fits open_
          simp only [List.head?_nil, Option.map_none, Option.getD_none] at docs_ cells_
          simp [docs_, cells_, fits]
    | cons next behind ih =>
      cases folds with
      | nil => simp at same
      | cons fold rest =>
        simp only [List.map_cons (l := rest), List.map_cons (a := met), List.cons.injEq] at same
        obtain ⟨open_, rfl⟩ := told_open same.1
        obtain ⟨fits, docs_, cells_⟩ := on.1
        replace fits := fits open_
        simp only [List.head?_cons, Option.map_some, Option.getD_some] at docs_ cells_
        obtain ⟨a, b, c⟩ := ih same.2 on.2
        refine ⟨by rw [List.foldl_cons, ← docs_, a], ?_, ?_⟩
        · rw [List.flatten_cons, after_append, ← cells_, b]
        · rw [List.flatten_cons, took_append, ← cells_]; exact ⟨fits, c⟩
  refine ⟨lands.1, ?_⟩
  rw [← lands.2.1]
  exact follow_untold lands.2.2 all

/-! ### A list, a tree, a keyed field, and the texts in their items

Such a field is slots, each named by its path: an item's place, its parent, one of its values, a map's entry
and a text housed in an item. An item is named by its id, which no re-key moves, so only the texts' own
characters are named by keys. An edit puts a value in slots, adds to a count or clears all at and under a path.
A follow is handed folds where no two of their edits touch one slot: what was put and changed since, taken away
and put back, or counted up and down again is a history the pages do not show. An op of a text goes by the
text's rule (`whole`) among its text's own, and none touches a text an edit clears.

A fold in which any text of the field was re-keyed is kept as one that did not take effect whole
(`rekeyed_tells`), so no two folds handed name a character by two keys. -/

abbrev Slot := List Nat

inductive Touch where
  | put (slot : Slot) (value : Nat)
  | add (slot : Slot) (more : Int)
  | clear (path : Slot)
deriving DecidableEq

abbrev Slots := Slot → Option Int

def Touch.covers : Touch → Slot → Bool
  | .put slot _, at_ => slot = at_
  | .add slot _, at_ => slot = at_
  | .clear path, at_ => path.isPrefixOf at_

def Touch.clears : Touch → Slot → Bool
  | .clear path, at_ => path.isPrefixOf at_
  | _, _ => false

def Touch.act (touch : Touch) (at_ : Slot) (held : Option Int) : Option Int :=
  if touch.covers at_ then
    match touch with
    | .put _ value => some value
    | .add _ more => some (held.getD 0 + more)
    | .clear _ => none
  else held

/-- Whether no slot is touched by both. -/
def Touch.apart : Touch → Touch → Bool
  | .clear a, .clear b => !(a.isPrefixOf b || b.isPrefixOf a)
  | .clear a, .put b _ => !a.isPrefixOf b
  | .clear a, .add b _ => !a.isPrefixOf b
  | .put a _, other => !other.covers a
  | .add a _, other => !other.covers a

/-- The touch changed what it met. -/
def Touch.met (held : Slots) : Touch → Prop
  | .put slot value => held slot ≠ some (value : Int)
  | .add _ more => more ≠ 0
  | .clear path => ∃ at_, path.isPrefixOf at_ = true ∧ (held at_).isSome = true

/-- What a touch handed to a device tells it, over what it holds and what the documents show. -/
def Touch.tells (held now : Slots) : Touch → Prop
  | .put slot value => held slot ≠ some (value : Int) ∧ now slot = some (value : Int)
  | .add slot more => more ≠ 0 ∧ now slot = some ((held slot).getD 0 + more)
  | .clear path => (∃ at_, path.isPrefixOf at_ = true ∧ (held at_).isSome = true) ∧
      ∀ at_, path.isPrefixOf at_ = true → now at_ = none

/-- One edit of a record: an op of the text housed at a path, or a touch. -/
inductive Edit where
  | text (at_ : Slot) (op : Op)
  | touch (touch : Touch)
deriving DecidableEq

structure Listed where
  texts : Slot → Cells
  slots : Slots

def Edit.act (st : Listed) : Edit → Listed
  | .text at_ op => ⟨fun b => if b = at_ then after [op] (st.texts b) else st.texts b, st.slots⟩
  | .touch t => ⟨fun b => if t.clears b then fun _ => .gone else st.texts b, fun s => t.act s (st.slots s)⟩

def edited (edits : List Edit) (st : Listed) : Listed := edits.foldl Edit.act st

def Edit.met (st : Listed) : Edit → Prop
  | .text at_ op => Took (st.texts at_) [op]
  | .touch t => t.met st.slots

/-- Each edit took effect whole. -/
def Meets (st : Listed) : List Edit → Prop
  | [] => True
  | edit :: later => edit.met st ∧ Meets (edit.act st) later

def Edit.apart : Edit → Edit → Bool
  | .text _ _, .text _ _ => true
  | .text at_ _, .touch t => !t.clears at_
  | .touch t, .text at_ _ => !t.clears at_
  | .touch a, .touch b => a.apart b

def opsAt (at_ : Slot) (edits : List Edit) : List Op :=
  edits.filterMap fun | .text b op => if b = at_ then some op else none | .touch _ => none

def housed (edits : List Edit) : List Slot :=
  edits.filterMap fun | .text b _ => some b | .touch _ => none

def allApart : List Edit → Bool
  | [] => true
  | edit :: later => later.all edit.apart && allApart later

/-- What a follow asks of the folds it hands. -/
def alone (edits : List Edit) : Bool :=
  allApart edits && (housed edits).all fun at_ => whole (opsAt at_ edits)

theorem apart_uncovered {a b : Touch} (free : a.apart b = true) {at_ : Slot} (on : a.covers at_ = true) :
    b.covers at_ = false := by
  cases a with
  | put slot value =>
    simp only [Touch.covers, decide_eq_true_eq] at on; subst on
    cases b <;> simpa [Touch.apart] using free
  | add slot more =>
    simp only [Touch.covers, decide_eq_true_eq] at on; subst on
    cases b <;> simpa [Touch.apart] using free
  | clear path =>
    simp only [Touch.covers] at on
    cases b with
    | put slot value =>
      simp only [Touch.covers, decide_eq_false_iff_not]
      intro eq; subst eq; simp [Touch.apart, on] at free
    | add slot more =>
      simp only [Touch.covers, decide_eq_false_iff_not]
      intro eq; subst eq; simp [Touch.apart, on] at free
    | clear other =>
      simp only [Touch.covers]
      cases both : other.isPrefixOf at_ with
      | false => rfl
      | true =>
        rw [List.isPrefixOf_iff_prefix] at on both
        simp only [Touch.apart, Bool.not_eq_true', Bool.or_eq_false_iff] at free
        rcases Nat.le_total path.length other.length with le | le
        · have := List.isPrefixOf_iff_prefix.mpr (List.prefix_of_prefix_length_le on both le)
          rw [this] at free; exact absurd free.1 (by simp)
        · have := List.isPrefixOf_iff_prefix.mpr (List.prefix_of_prefix_length_le both on le)
          rw [this] at free; exact absurd free.2 (by simp)

/-- A slot none of `edits` touches holds what it held. -/
theorem untouched_slot {at_ : Slot} (edits : List Edit) {st : Listed}
    (free : ∀ t, Edit.touch t ∈ edits → t.covers at_ = false) : (edited edits st).slots at_ = st.slots at_ := by
  induction edits generalizing st with
  | nil => rfl
  | cons edit later ih =>
    show (edited later (edit.act st)).slots at_ = _
    rw [ih fun t mem => free t (List.mem_cons_of_mem _ mem)]
    cases edit with
    | text b op => rfl
    | touch t => simp [Edit.act, Touch.act, free t (List.mem_cons_self ..)]

/-- **A touch handed is one change between what the device holds and what the pages show.** -/
theorem touch_untold {st : Listed} {edits : List Edit} (met : Meets st edits) (free : allApart edits = true) :
    ∀ t, Edit.touch t ∈ edits → t.tells st.slots (edited edits st).slots := by
  induction edits generalizing st with
  | nil => simp
  | cons edit later ih =>
    simp only [allApart, Bool.and_eq_true, List.all_eq_true] at free
    intro t mem
    have now : edited (edit :: later) st = edited later (edit.act st) := rfl
    rw [now]
    rcases List.mem_cons.mp mem with here | past
    · subst here
      have rest : ∀ at_, t.covers at_ = true →
          (edited later (Edit.act st (.touch t))).slots at_ = t.act at_ (st.slots at_) := by
        intro at_ on
        rw [untouched_slot later fun other mem => apart_uncovered (free.1 _ mem) on]; rfl
      have was := met.1
      cases t with
      | put slot value => exact ⟨was, by rw [rest slot (by simp [Touch.covers])]; simp [Touch.act, Touch.covers]⟩
      | add slot more => exact ⟨was, by rw [rest slot (by simp [Touch.covers])]; simp [Touch.act, Touch.covers]⟩
      | clear path => exact ⟨was, fun at_ on => by rw [rest at_ on]; simp [Touch.act, Touch.covers, on]⟩
    · have told := ih met.2 free.2 t past
      have same : ∀ at_, t.covers at_ = true → (edit.act st).slots at_ = st.slots at_ := by
        intro at_ on
        cases edit with
        | text b op => rfl
        | touch first =>
          have off : first.covers at_ = false := by
            cases hit : first.covers at_ with
            | false => rfl
            | true => rw [apart_uncovered (free.1 _ past) hit] at on; cases on
          simp [Edit.act, Touch.act, off]
      cases t with
      | put slot value => exact ⟨by rw [← same slot (by simp [Touch.covers])]; exact told.1, told.2⟩
      | add slot more => exact ⟨told.1, by rw [← same slot (by simp [Touch.covers])]; exact told.2⟩
      | clear path =>
        obtain ⟨⟨at_, on, stood⟩, gone⟩ := told
        exact ⟨⟨at_, on, by rw [← same at_ on]; exact stood⟩, gone⟩

/-- A text no edit clears goes by its own ops alone. -/
theorem text_alone {at_ : Slot} (edits : List Edit) {st : Listed}
    (free : ∀ t, Edit.touch t ∈ edits → t.clears at_ = false) :
    (edited edits st).texts at_ = after (opsAt at_ edits) (st.texts at_) ∧
      (Meets st edits → Took (st.texts at_) (opsAt at_ edits)) := by
  induction edits generalizing st with
  | nil => exact ⟨rfl, fun _ => trivial⟩
  | cons edit later ih =>
    obtain ⟨on, took⟩ := @ih (edit.act st) fun t mem => free t (List.mem_cons_of_mem _ mem)
    have now : edited (edit :: later) st = edited later (edit.act st) := rfl
    rw [now, on]
    cases edit with
    | touch t =>
      have same : (Edit.act st (.touch t)).texts at_ = st.texts at_ := by
        simp [Edit.act, free t (List.mem_cons_self ..)]
      rw [same] at took ⊢
      exact ⟨rfl, fun met => took met.2⟩
    | text b op =>
      by_cases here : b = at_
      · subst here
        have step : (Edit.act st (.text b op)).texts b = after [op] (st.texts b) := by simp [Edit.act]
        have ops : opsAt b (.text b op :: later) = [op] ++ opsAt b later := by simp [opsAt]
        rw [step] at took ⊢
        rw [ops, after_append]
        exact ⟨rfl, fun met => (took_append _ _).mpr ⟨met.1, took met.2⟩⟩
      · have off : ¬at_ = b := fun eq => here eq.symm
        have same : (Edit.act st (.text b op)).texts at_ = st.texts at_ := by simp [Edit.act, off]
        have ops : opsAt at_ (.text b op :: later) = opsAt at_ later := by simp [opsAt, here]
        rw [same] at took ⊢
        rw [ops]
        exact ⟨rfl, fun met => took met.2⟩

theorem apart_text {edits : List Edit} (free : allApart edits = true) {at_ : Slot} {op : Op} {t : Touch}
    (typed : Edit.text at_ op ∈ edits) (touched : Edit.touch t ∈ edits) : t.clears at_ = false := by
  induction edits with
  | nil => cases typed
  | cons edit later ih =>
    simp only [allApart, Bool.and_eq_true, List.all_eq_true] at free
    rcases List.mem_cons.mp typed with here | past <;> rcases List.mem_cons.mp touched with this_ | past'
    · rw [← here] at this_; cases this_
    · subst here; simpa [Edit.apart] using free.1 _ past'
    · subst this_; simpa [Edit.apart] using free.1 _ past
    · exact ih free.2 past past'

/-- **A follow of a list, a tree or a keyed field tells nothing the pages do not**, of its slots or of the
texts in its items. -/
theorem listed_untold {st : Listed} {edits : List Edit} (met : Meets st edits) (all : alone edits = true) :
    ∀ edit ∈ edits, match edit with
      | .touch t => t.tells st.slots (edited edits st).slots
      | .text at_ op => op.tells (st.texts at_) ((edited edits st).texts at_) := by
  simp only [alone, Bool.and_eq_true, List.all_eq_true] at all
  intro edit mem
  cases edit with
  | touch t => exact touch_untold met all.1 t mem
  | text at_ op =>
    obtain ⟨eq, took⟩ := @text_alone at_ edits st fun t touched => apart_text all.1 mem touched
    show op.tells _ _
    rw [eq]
    exact follow_untold (took met) (all.2 at_ (List.mem_filterMap.mpr ⟨_, mem, rfl⟩)) op
      (List.mem_filterMap.mpr ⟨_, mem, by simp⟩)

/-- The rule holds of the later folds where it holds of all, which is all `nearer_handed` asks of `whole`, so
the floor is one for every kind. -/
theorem alone_last {a b' : List Edit} (all : alone (a ++ b') = true) : alone b' = true := by
  induction a with
  | nil => exact all
  | cons edit a ih =>
    apply ih
    simp only [alone, List.cons_append, allApart, Bool.and_eq_true, List.all_eq_true] at all ⊢
    refine ⟨all.1.2, fun at_ mem => ?_⟩
    have was := all.2 at_ (by
      cases edit with
      | touch t => simpa [housed] using mem
      | text b op => simp only [housed, List.filterMap_cons] at mem ⊢; exact List.mem_cons_of_mem _ mem)
    cases edit with
    | touch t => simpa [opsAt] using was
    | text b op =>
      by_cases here : b = at_
      · have ops : opsAt at_ (.text b op :: (a ++ b')) = [op] ++ opsAt at_ (a ++ b') := by simp [opsAt, here]
        rw [ops] at was; exact whole_last was
      · simpa [opsAt, here] using was

/-- What one fold hands: a list's item put, one changed, one dropped, one typed in, each alone. -/
theorem one_edit (edit : Edit) (fits : ∀ at_ op, edit = .text at_ op → whole [op] = true) :
    alone [edit] = true := by
  cases edit with
  | touch t => simp [alone, allApart, housed]
  | text at_ op => simpa [alone, allApart, housed, opsAt] using fits at_ op rfl

/-- **Two devices working in two items are handed each other's folds**, and so is one adding an item and then
typing in it: item 1 of place 0 and value 1, and the text at `[1, 2]`. -/
theorem items_handed :
    alone [.touch (.put [1, 1] 40), .touch (.put [2, 1] 41), .touch (.clear [3])] = true ∧
    alone [.touch (.put [1, 0] 5), .touch (.put [1, 1] 40), .text [1, 2] (.insert 7 83)] = true := by decide

/-- **Each history the rule keeps back is one the pages do not show**: a value put and changed, an item put or
typed in and dropped, a member removed and put back, a count up and down again. The last two leave the slots
as they were. -/
theorem history_kept_back :
    alone [.touch (.put [1, 1] 83), .touch (.put [1, 1] 40)] = false ∧
    alone [.touch (.put [1, 1] 83), .touch (.clear [1])] = false ∧
    alone [.text [1, 2] (.insert 7 83), .touch (.clear [1])] = false ∧
    alone [.touch (.clear [1, 1]), .touch (.put [1, 1] 40)] = false ∧
    alone [.touch (.add [1] 5), .touch (.add [1] (-5))] = false := by decide

/-- **Why a fold that re-keyed a text is handed to none**: 83 goes in at key 7, the text is re-keyed so that it
stands at 9, and its delete names 9. The edits touch no character twice, and what the first tells is gone. -/
theorem rekeyed_tells :
    let at7 : Cells := after [.insert 7 83] fun _ => .absent
    let rekeyed : Cells := fun id => if id = 9 then at7 7 else .absent
    alone [.text [1, 2] (.insert 7 83), .text [1, 2] (.delete 9)] = true ∧
    (rekeyed 9).stands = true ∧ ∀ id, (after [.delete 9] rekeyed id).stands = false := by
  refine ⟨by decide, by decide, fun id => ?_⟩
  by_cases here : id = 9
  · subst here; decide
  · have off : ¬9 = id := fun eq => here eq.symm
    simp [here, off, Op.act, Cell.stands]

/-! ### A tree's nodes

A page shows a node where it and every node above it stand. Dropping a node leaves those under it in the
documents, so an edit of one can stand there and show on no page. An op of a node took effect whole only where
the node is shown, its new parent with it. A follow of a tree is then handed no folds in which a drop comes
after an edit of another node, for no op names the nodes above its own (`dropped_above`). -/

/-- Each node's parent: `none` for one that does not stand, `some none` for one at the root. -/
abbrev Nodes := Nat → Option (Option Nat)

/-- The node is shown, and `off` is not among it and those above it. -/
inductive Clear (nodes : Nodes) (off : Nat) : Nat → Prop where
  | root {id : Nat} (stands : nodes id = some none) (other : id ≠ off) : Clear nodes off id
  | under {id above : Nat} (stands : nodes id = some (some above)) (other : id ≠ off)
      (shown : Clear nodes off above) : Clear nodes off id

inductive Shown (nodes : Nodes) : Nat → Prop where
  | root {id : Nat} (stands : nodes id = some none) : Shown nodes id
  | under {id above : Nat} (stands : nodes id = some (some above)) (shown : Shown nodes above) : Shown nodes id

/-- An op by what it does to the nodes: one put or moved under a parent, one edited, one dropped. -/
inductive Move where
  | hang (id : Nat) (parent : Option Nat)
  | edit (id : Nat)
  | drop (id : Nat)
deriving DecidableEq

def Move.act (nodes : Nodes) : Move → Nodes
  | .hang id parent => fun at_ => if at_ = id then some parent else nodes at_
  | .edit _ => nodes
  | .drop id => fun at_ => if at_ = id then none else nodes at_

def Move.met (nodes : Nodes) : Move → Prop
  | .hang _ none => True
  | .hang id (some parent) => Clear nodes id parent
  | .edit id => Shown nodes id
  | .drop id => Shown nodes id

def Moves (nodes : Nodes) : List Move → Prop
  | [] => True
  | move :: later => move.met nodes ∧ Moves (move.act nodes) later

def moved (moves : List Move) (nodes : Nodes) : Nodes := moves.foldl Move.act nodes

def Move.drops : Move → Bool
  | .drop _ => true
  | _ => false

/-- No node is dropped once another op ran. -/
def steady : List Move → Bool
  | [] => true
  | .drop _ :: later => steady later
  | _ :: later => later.all (!·.drops)

theorem clear_hung {nodes : Nodes} {id : Nat} {parent : Option Nat} {at_ : Nat} (off : Clear nodes id at_) :
    Shown (Move.act nodes (.hang id parent)) at_ := by
  induction off with
  | root stands other => exact .root (by simp [Move.act, other, stands])
  | under stands other _ ih => exact .under (by simp [Move.act, other]; exact stands) ih

/-- A node hung is shown, and so is every node that was. -/
theorem hang_shows {nodes : Nodes} {id : Nat} {parent : Option Nat} (met : (Move.hang id parent).met nodes) :
    Shown (Move.act nodes (.hang id parent)) id ∧
      ∀ at_, Shown nodes at_ → Shown (Move.act nodes (.hang id parent)) at_ := by
  have here : Shown (Move.act nodes (.hang id parent)) id := by
    cases parent with
    | none => exact .root (by simp [Move.act])
    | some above => exact .under (above := above) (by simp [Move.act]) (clear_hung met)
  refine ⟨here, fun at_ was => ?_⟩
  induction was with
  | @root at_ stands =>
    by_cases eq : at_ = id
    · subst eq; exact here
    · exact .root (by simp [Move.act, eq, stands])
  | @under at_ above stands _ ih =>
    by_cases eq : at_ = id
    · subst eq; exact here
    · exact .under (by simp [Move.act, eq]; exact stands) ih

theorem shown_stays {moves : List Move} {nodes : Nodes} (met : Moves nodes moves)
    (none_ : moves.all (!·.drops) = true) {at_ : Nat} (was : Shown nodes at_) : Shown (moved moves nodes) at_ := by
  induction moves generalizing nodes with
  | nil => exact was
  | cons move later ih =>
    simp only [List.all_cons, Bool.and_eq_true] at none_
    refine ih met.2 none_.2 ?_
    cases move with
    | hang id parent => exact (hang_shows met.1).2 at_ was
    | edit id => exact was
    | drop id => simp [Move.drops] at none_

theorem steady_calm {moves : List Move} (calm : moves.all (!·.drops) = true) : steady moves = true := by
  cases moves with
  | nil => rfl
  | cons move later =>
    simp only [List.all_cons, Bool.and_eq_true] at calm
    cases move with
    | drop id => simp [Move.drops] at calm
    | hang id parent => exact calm.2
    | edit id => exact calm.2

/-- **Every node a handed op put, moved or edited is one the pages show.** -/
theorem touched_shown {moves : List Move} {nodes : Nodes} (met : Moves nodes moves)
    (rule : steady moves = true) : ∀ move ∈ moves, match move with
      | .hang id _ | .edit id => Shown (moved moves nodes) id
      | .drop _ => True := by
  induction moves generalizing nodes with
  | nil => simp
  | cons first later ih =>
    intro move mem
    cases first with
    | drop id =>
      rcases List.mem_cons.mp mem with here | past
      · subst here; trivial
      · exact ih met.2 rule move past
    | hang id parent =>
      have calm : later.all (!·.drops) = true := rule
      rcases List.mem_cons.mp mem with here | past
      · subst here; exact shown_stays met.2 calm (hang_shows met.1).1
      · exact ih met.2 (steady_calm calm) move past
    | edit id =>
      have calm : later.all (!·.drops) = true := rule
      rcases List.mem_cons.mp mem with here | past
      · subst here; exact shown_stays met.2 calm met.1
      · exact ih met.2 (steady_calm calm) move past

theorem steady_last {a b : List Move} (rule : steady (a ++ b) = true) : steady b = true := by
  induction a with
  | nil => exact rule
  | cons move a ih =>
    cases move with
    | drop id => exact ih rule
    | hang id parent => exact steady_calm (by simp [steady, List.all_append] at rule ⊢; exact rule.2)
    | edit id => exact steady_calm (by simp [steady, List.all_append] at rule ⊢; exact rule.2)

/-- **A child put under a node dropped after it stands in the documents and shows on no page**: node 1 at the
root, 2 put under it, 1 dropped. Its slots are touched once each, so that rule alone would hand it. -/
theorem dropped_above :
    let nodes : Nodes := fun id => if id = 1 then some none else none
    let moves : List Move := [.hang 2 (some 1), .drop 1]
    steady moves = false ∧ moved moves nodes 2 = some (some 1) ∧ ¬Shown (moved moves nodes) 2 := by
  refine ⟨by decide, by decide, fun shown => ?_⟩
  cases shown with
  | root stands => exact absurd stands (by decide)
  | @under _ above stands up =>
    have eq : above = 1 := by simpa [moved, Move.act] using stands.symm
    subst eq
    cases up with
    | root stands => exact absurd stands (by decide)
    | under stands _ => simp [moved, Move.act] at stands

/-! ### The ops as sent, and when each took effect whole

What joins the slots to the fold. An item's slots lie under its id: its seat at `[id, 0]`, the key it stands at
with its parent, and its values, entries and texts past that. `Sent.Ran` is the fold's step only where an op took
effect whole. Every other way the fold runs one is no step here, and the record that holds it is kept as not
whole: an op of an item that does not stand or shows on no page, a put of an id that stands, a drop or a move
come ahead of its item (docs/spec/sync/peers.yaml, Ahead) in its own fold, the put that meets it in a later one,
whether it is dropped there, moved or left at home, a key already taken, a move that would close a cycle, a write
its floor refuses, and one that changes nothing. The premises name neither a taken key nor a floor, so the gate
rows `list in part` and `tree in part` hold the fold to both. An id is minted once, by its writer's counter, so no
put here is of an id that was dropped; one that a writer forged shows the nodes left under it on the page itself.

An op names two things no slot of it holds. The heads of an entry's path are prefixes of the slot it puts, so
they say no more than it, and a clear above takes both. A room record's rank is kept with a record only where an
op of it left it as a floor, a slot beside the value it wrote, which the documents hold and answer; where none
did it changed nothing, and the record is kept without it (`idle_rank`); a device reads it only to fold. -/

inductive Sent where
  | nest (id seat : Nat) (values : List (Slot × Nat))
  | hang (id seat : Nat)
  | edit (id : Nat) (touch : Touch)
  | typed (id : Nat) (at_ : Slot) (op : Op)
  | drop (id : Nat)

def Sent.id : Sent → Nat
  | .nest id .. | .hang id _ | .edit id _ | .typed id .. | .drop id => id

def Sent.edits : Sent → List Edit
  | .nest id seat values => .touch (.put [id, 0] seat) :: values.map fun (at_, v) => .touch (.put (id :: at_) v)
  | .hang id seat => [.touch (.put [id, 0] seat)]
  | .edit _ touch => [.touch touch]
  | .typed id at_ op => [.text (id :: at_) op]
  | .drop id => [.touch (.clear [id])]

/-- The nodes the slots hold, `above` reading a seat's parent; a list's items have none. -/
def nodesOf (above : Int → Option Nat) (slots : Slots) : Nodes := fun id => (slots [id, 0]).map above

def Sent.move (above : Int → Option Nat) : Sent → Move
  | .nest id seat _ | .hang id seat => .hang id (above seat)
  | .edit id _ | .typed id .. => .edit id
  | .drop id => .drop id

/-- A touch of an item's own slots, its seat aside. -/
def Touch.inside (id : Nat) (touch : Touch) : Prop := ∀ other, touch.covers [other, 0] = false ∧
  ∀ at_, touch.covers at_ = true → ∃ rest, at_ = id :: rest

/-- What the fold holds: the slots, the texts, and the items a drop or a move that came ahead waits on. -/
structure Fielded where
  at_ : Listed
  waits : Nat → Prop

inductive Sent.Ran (above : Int → Option Nat) (st : Fielded) : Sent → Prop where
  | nest {id seat : Nat} {values : List (Slot × Nat)}
      (fresh : ∀ rest, st.at_.slots (id :: rest) = none) (unmet : ¬st.waits id)
      (under : (Move.hang id (above seat)).met (nodesOf above st.at_.slots))
      (once : (values.map (·.1)).Nodup) (apart : ∀ v ∈ values, v.1 ≠ [0]) :
      Sent.Ran above st (.nest id seat values)
  | hang {id seat : Nat} (shown : Shown (nodesOf above st.at_.slots) id)
      (under : (Move.hang id (above seat)).met (nodesOf above st.at_.slots))
      (moved : st.at_.slots [id, 0] ≠ some (seat : Int)) : Sent.Ran above st (.hang id seat)
  | edit {id : Nat} {touch : Touch} (shown : Shown (nodesOf above st.at_.slots) id)
      (own : touch.inside id) (met : touch.met st.at_.slots) : Sent.Ran above st (.edit id touch)
  | typed {id : Nat} {at_ : Slot} {op : Op} (shown : Shown (nodesOf above st.at_.slots) id)
      (met : Took (st.at_.texts (id :: at_)) [op]) : Sent.Ran above st (.typed id at_ op)
  | drop {id : Nat} (shown : Shown (nodesOf above st.at_.slots) id) : Sent.Ran above st (.drop id)

def Runs (above : Int → Option Nat) (st : Fielded) : List Sent → Prop
  | [] => True
  | op :: later => op.Ran above st ∧ Runs above ⟨edited op.edits st.at_, st.waits⟩ later

theorem edited_append (a b : List Edit) (st : Listed) : edited (a ++ b) st = edited b (edited a st) := by
  simp [edited]

theorem meets_append {a b : List Edit} {st : Listed} (first : Meets st a) (later : Meets (edited a st) b) :
    Meets st (a ++ b) := by
  induction a generalizing st with
  | nil => exact later
  | cons edit a ih => exact ⟨first.1, ih first.2 later⟩

theorem shown_stands {nodes : Nodes} {id : Nat} (shown : Shown nodes id) : (nodes id).isSome = true := by
  cases shown with
  | root stands => simp [stands]
  | under stands _ => simp [stands]

/-- Values put in slots that hold nothing, no slot twice, each change what they meet. -/
theorem puts_meet {id : Nat} (values : List (Slot × Nat)) {st : Listed} (once : (values.map (·.1)).Nodup)
    (fresh : ∀ v ∈ values, st.slots (id :: v.1) = none) :
    Meets st (values.map fun (at_, v) => .touch (.put (id :: at_) v)) := by
  induction values generalizing st with
  | nil => trivial
  | cons v values ih =>
    simp only [List.map_cons, List.nodup_cons, List.mem_map, not_exists, not_and] at once
    refine ⟨by simp [Edit.met, Touch.met, fresh v (List.mem_cons_self ..)], ih once.2 fun other mem => ?_⟩
    have off : ¬v.1 = other.1 := fun eq => once.1 other mem eq.symm
    simp [Edit.act, Touch.act, Touch.covers, off, fresh other (List.mem_cons_of_mem _ mem)]

theorem ran_meets {above : Int → Option Nat} {st : Fielded} {op : Sent} (ran : op.Ran above st) :
    Meets st.at_ op.edits := by
  cases ran with
  | nest fresh unmet under once apart =>
    refine ⟨by simp [Edit.met, Touch.met, fresh], puts_meet _ once fun v mem => ?_⟩
    have off : ¬[0] = v.1 := fun eq => apart v mem eq.symm
    simp [Edit.act, Touch.act, Touch.covers, off, fresh]
  | hang shown under moved => exact ⟨moved, trivial⟩
  | edit shown own met => exact ⟨met, trivial⟩
  | typed shown met => exact ⟨met, trivial⟩
  | @drop id shown =>
    have stood := shown_stands shown
    exact ⟨⟨[id, 0], by simp [List.isPrefixOf], by simpa [nodesOf] using stood⟩, trivial⟩

theorem runs_meet {above : Int → Option Nat} {ops : List Sent} {st : Fielded} (runs : Runs above st ops) :
    Meets st.at_ (ops.flatMap Sent.edits) := by
  induction ops generalizing st with
  | nil => trivial
  | cons op later ih =>
    rw [List.flatMap_cons]
    exact meets_append (ran_meets runs.1) (ih runs.2)

/-- The slots an op leaves are the nodes its move leaves. -/
theorem ran_moves {above : Int → Option Nat} {st : Fielded} {op : Sent} (ran : op.Ran above st) :
    nodesOf above (edited op.edits st.at_).slots = (op.move above).act (nodesOf above st.at_.slots) ∧
      (op.move above).met (nodesOf above st.at_.slots) := by
  cases ran with
  | @nest id seat values fresh unmet under once apart =>
    refine ⟨funext fun other => ?_, under⟩
    have rest : (edited (values.map fun (at_, v) => .touch (.put (id :: at_) v))
        (Edit.act st.at_ (.touch (.put [id, 0] seat)))).slots [other, 0] =
        (Edit.act st.at_ (.touch (.put [id, 0] seat))).slots [other, 0] := by
      refine untouched_slot _ fun t mem => ?_
      simp only [List.mem_map, Edit.touch.injEq] at mem
      obtain ⟨v, at_, rfl⟩ := mem
      have off : ¬v.1 = [0] := apart v at_
      simp [Touch.covers, off]
    show Option.map above ((edited _ (Edit.act _ _)).slots [other, 0]) = _
    rw [rest]
    by_cases here : other = id
    · subst here; simp [Edit.act, Touch.act, Touch.covers, Sent.move, Move.act]
    · have off : ¬id = other := fun eq => here eq.symm
      simp [Edit.act, Touch.act, Touch.covers, Sent.move, Move.act, here, off, nodesOf]
  | @hang id seat shown under moved =>
    refine ⟨funext fun other => ?_, under⟩
    by_cases here : other = id
    · subst here; simp [Sent.edits, edited, nodesOf, Edit.act, Touch.act, Touch.covers, Sent.move, Move.act]
    · have off : ¬id = other := fun eq => here eq.symm
      simp [Sent.edits, edited, nodesOf, Edit.act, Touch.act, Touch.covers, Sent.move, Move.act, here, off]
  | edit shown own met =>
    exact ⟨funext fun other => by
      simp [Sent.edits, edited, nodesOf, Edit.act, Touch.act, (own other).1, Sent.move, Move.act], shown⟩
  | typed shown met => exact ⟨rfl, shown⟩
  | @drop id shown =>
    refine ⟨funext fun other => ?_, shown⟩
    by_cases here : other = id
    · subst here
      simp [Sent.edits, edited, nodesOf, Edit.act, Touch.act, Touch.covers, Sent.move, Move.act]
    · have off : ¬id = other := fun eq => here eq.symm
      simp [Sent.edits, edited, nodesOf, Edit.act, Touch.act, Touch.covers, Sent.move, Move.act, here, off]

theorem runs_move {above : Int → Option Nat} {ops : List Sent} {st : Fielded} (runs : Runs above st ops) :
    Moves (nodesOf above st.at_.slots) (ops.map (Sent.move above)) ∧
      nodesOf above (edited (ops.flatMap Sent.edits) st.at_).slots =
        moved (ops.map (Sent.move above)) (nodesOf above st.at_.slots) := by
  induction ops generalizing st with
  | nil => exact ⟨trivial, rfl⟩
  | cons op later ih =>
    obtain ⟨eq, met⟩ := ran_moves runs.1
    obtain ⟨moves, last⟩ := ih runs.2
    rw [List.flatMap_cons, edited_append, last]
    rw [show nodesOf above (Fielded.at_ ⟨edited op.edits st.at_, st.waits⟩).slots = _ from eq] at moves ⊢
    exact ⟨⟨met, moves⟩, rfl⟩

/-- **A follow of a list, a tree or a keyed field tells nothing the pages do not.** Every op of the folds handed
tells one change of each slot it names, between what the device holds and what the documents show, or a character
or a mark that stands, and every item it puts, moves, edits or types in is one the pages show. -/
theorem sent_untold {above : Int → Option Nat} {st : Fielded} {ops : List Sent} (runs : Runs above st ops)
    (all : alone (ops.flatMap Sent.edits) = true) (rule : steady (ops.map (Sent.move above)) = true) :
    let now := edited (ops.flatMap Sent.edits) st.at_
    ∀ op ∈ ops, (∀ edit ∈ op.edits, match edit with
        | .touch t => t.tells st.at_.slots now.slots
        | .text at_ op => op.tells (st.at_.texts at_) (now.texts at_)) ∧
      ((op.move above).drops = true ∨ Shown (nodesOf above now.slots) op.id) := by
  intro now op mem
  refine ⟨fun edit held => listed_untold (runs_meet runs) all edit (List.mem_flatMap.mpr ⟨op, mem, held⟩), ?_⟩
  obtain ⟨moves, last⟩ := runs_move runs
  have shown := touched_shown moves rule _ (List.mem_map.mpr ⟨op, mem, rfl⟩)
  show _ ∨ Shown (nodesOf above (edited _ _).slots) _
  rw [last]
  cases op with
  | drop id => exact .inl rfl
  | nest id seat values => exact .inr shown
  | hang id seat => exact .inr shown
  | edit id touch => exact .inr shown
  | typed id at_ op => exact .inr shown

/-- A room record's rank: the principal it ranks under and its place in that principal's order. -/
structure Ranked where
  principal : Nat
  place : Nat
deriving DecidableEq

def Ranked.admits (rank : Ranked) : Option Ranked → Bool
  | none => true
  | some floor => floor.principal ≠ rank.principal ∨ floor.place < rank.place

def Ranked.moves (rank : Ranked) : Option Ranked → Bool
  | none => true
  | some floor => floor.principal = rank.principal

/-- A write of a slot that guards itself with a floor: a move, an assignment, an entry's put, take or unset. -/
def floored (rank : Option Ranked) (value : Option Nat) (held : Option Nat × Option Ranked) :
    Option Nat × Option Ranked :=
  match rank with
  | none => (value, held.2)
  | some rank => if rank.admits held.2 then (value, if rank.moves held.2 then some rank else held.2) else held

def rankedWrites (rank : Option Ranked) (writes : List (Slot × Option Nat))
    (slots : Slot → Option Nat × Option Ranked) : Slot → Option Nat × Option Ranked :=
  writes.foldl (fun slots (at_, value) => fun s => if s = at_ then floored rank value (slots s) else slots s) slots

/-- Each write is let through, and none leaves the rank as a floor. -/
def Idle (rank : Ranked) : List (Slot × Option Nat) → (Slot → Option Nat × Option Ranked) → Prop
  | [], _ => True
  | (at_, value) :: later, slots =>
    rank.admits (slots at_).2 = true ∧ rank.moves (slots at_).2 = false ∧
      Idle rank later fun s => if s = at_ then floored (some rank) value (slots s) else slots s

/-- **A rank no op left as a floor and none was refused by changed nothing**: the record folds to the same
slots without it, so the fold keeps it without it. -/
theorem idle_rank {rank : Ranked} (writes : List (Slot × Option Nat)) {slots : Slot → Option Nat × Option Ranked}
    (idle : Idle rank writes slots) : rankedWrites (some rank) writes slots = rankedWrites none writes slots := by
  induction writes generalizing slots with
  | nil => rfl
  | cons write later ih =>
    obtain ⟨at_, value⟩ := write
    have step : (fun s => if s = at_ then floored (some rank) value (slots s) else slots s) =
        fun s => if s = at_ then floored none value (slots s) else slots s := by
      funext s
      by_cases here : s = at_
      · subst here; simp [floored, idle.1, idle.2.1]
      · simp [here]
    have rest := ih idle.2.2
    simp only [rankedWrites, List.foldl_cons] at rest ⊢
    rw [rest, step]

/-- The fold as it stands, an op come ahead handed as a drop and the put that meets it as a put: the item's
value 83 is told and the item never stood. -/
theorem met_tells : let put : List Edit := [.touch (.put [7, 0] 1), .touch (.put [7, 1] 83)]
    alone put = true ∧ ∀ slots : Slots, slots [7, 1] = none →
      ¬(Touch.put [7, 1] 83).tells slots slots := by
  refine ⟨by decide, fun slots none_ told => ?_⟩
  have := told.2
  rw [none_] at this; cases this

/-! ### A follow that stops at its page's version

A follow may be answered up to `p`, the version its page named, while the head goes on. A former reader then
hears the head drop its folds, one version he may name after another, where a follow judged by the head alone
turns every answer at once (`told_once`). -/

/-- Whether a follow from `v` up to `p` is answered folds, over a head that keeps those from `least` on. -/
def reaches (p least v : Nat) : Bool := least ≤ v ∧ v ≤ p

/-- **An answer turns once**: folds dropped never come back. -/
theorem reaches_once {p least later v : Nat} (grew : least ≤ later) (now : reaches p later v = true) :
    reaches p least v = true := by
  simp only [reaches, decide_eq_true_eq] at *; omega

/-- How many times some answer of his turned, as the least version the head keeps goes from `least` through
each of `then_`. -/
def turns (p : Nat) : Nat → List Nat → Nat
  | _, [] => 0
  | least, next :: then_ => (if least < next ∧ least ≤ p then 1 else 0) + turns p next then_

/-- `turns` counts just the drops that turn an answer he can ask for. -/
theorem turns_heard {p least next : Nat} (grew : least ≤ next) :
    (least < next ∧ least ≤ p) ↔ ∃ v, reaches p least v ≠ reaches p next v := by
  constructor
  · rintro ⟨lt, le⟩
    refine ⟨least, ?_⟩
    have : ¬ next ≤ least := by omega
    simp [reaches, le, this]
  · rintro ⟨v, ne⟩
    by_cases lt : least < next
    · refine ⟨lt, ?_⟩
      by_cases le : least ≤ p
      · exact le
      · exact absurd (by simp only [reaches, decide_eq_decide]; omega) ne
    · have : least = next := by omega
      subst this; exact absurd rfl ne

/-- **A former reader hears that a text went on at most once a fold kept behind his page**, and once more when
the page's own version goes: `p - least` folds lead from `least` to `p`. -/
theorem turns_bound (p : Nat) : ∀ (least : Nat) (then_ : List Nat), (least :: then_).Pairwise (· ≤ ·) →
    turns p least then_ ≤ p + 1 - least
  | _, [], _ => Nat.zero_le _
  | least, next :: then_, grows => by
    have on := turns_bound p next then_ (List.pairwise_cons.mp grows).2
    have grew := (List.pairwise_cons.mp grows).1 next (by simp)
    simp only [turns]
    split <;> omega

/-- The bound is met: a page at 5 over folds kept from 2 on, then dropped one at a time, turns the answers from
2, 3, 4 and 5 in turn. -/
theorem turns_met : turns 5 2 [3, 4, 5, 6, 7] = 4 ∧
    [2, 3, 4, 5, 6].map (fun least => [2, 3, 4, 5].map (reaches 5 least)) =
      [[true, true, true, true], [false, true, true, true], [false, false, true, true],
        [false, false, false, true], [false, false, false, false]] := by decide

/-! ### A restore, the other reader of the kept folds -/

/-- What stands once a restore of `wrote` lands, `since` being the ops of the kept folds past the version it was
written on, or nothing where no kept fold reaches it (docs/spec/mutations/revisions.yaml, Patch). Its text is
found by undoing those over the head, what another typed since backed out and what another took staying
taken; where none reach, it is written over the head. -/
def restored (head : Cells) (since : Option (List Op)) (wrote : Nat → Bool) (id : Nat) : Bool :=
  match since with
  | some ops =>
    if ops.any fun | .insert at_ _ => at_ = id | _ => false then (head id).stands
    else wrote id && !deletes ops id
  | none => wrote id

/-- A character that stands stood before, or an op typed it. -/
theorem stands_typed {ops : List Op} {cells : Cells} {id : Nat} (now : (after ops cells id).stands = true) :
    (cells id).stands = true ∨ (ops.any fun | .insert at_ _ => at_ = id | _ => false) = true := by
  induction ops generalizing cells with
  | nil => exact .inl now
  | cons op ops ih =>
    rcases ih now with was | typed
    · rcases act_stands was with stood | ⟨char, rfl⟩
      · exact .inl stood
      · exact .inr (by simp)
    · exact .inr (by simp only [List.any_cons, typed, Bool.or_true])

/-- **A restore keeps what others typed since**, whatever the folds between took and whether or not a follow
may be handed them. -/
theorem restore_keeps {D : Type} {apply : D → List Op → D} {head : Kept D} (sound : head.Sound apply)
    {before behind : List (Met D)} {met : Met D} (eq : head.folds = before ++ met :: behind)
    (wrote : Nat → Bool) {id : Nat} (stands : (head.cells id).stands = true)
    (since : (met.cells id).stands = false) :
    restored head.cells (some ((met :: behind).flatMap (·.ops))) wrote id = true := by
  have on : Leads apply (met :: behind) head.docs head.cells := by
    unfold Kept.Sound at sound
    rw [eq] at sound
    exact leads_from sound
  have made := leads_after on
  rcases stands_typed (ops := (met :: behind).flatMap (·.ops)) (cells := met.cells) (made ▸ stands) with
    was | typed
  · rw [since] at was; cases was
  · simp only [restored, typed, ↓reduceIte, stands]

/-- No fold drops one the head keeps. -/
theorem fold_keeps {D : Type} (apply : D → List Op → D) (head : Kept D) (ops : List Op) :
    ∃ last, (head.fold apply ops).folds = head.folds ++ [last] := ⟨_, rfl⟩

def typed_over (folds : List (List Op)) : Kept Unit :=
  folds.foldl (Kept.fold fun _ _ => ()) ⟨(), after [.insert 1 104] fun _ => .absent, []⟩

/-- The design turned down, a head that drops the folds no follow is handed: a restore written on the text that
held 1 then finds none from there and takes the other writer's text away. Kept, they leave it: over one typed,
taken back and typed again (E7's round 4), over a record its handler corrected, and over a delete come ahead
of its insert, whose folds no follow is handed. -/
theorem dropped_loses :
    (∀ folds ∈ [[[Op.insert 2 111], [.delete 2], [.insert 3 111]], [[.insert 3 111, .insert 2 33, .delete 2]],
        [[.delete 2], [.insert 3 111], [.insert 2 33]]],
      let head := typed_over folds
      handed_folds (head.folds.map (·.told)) = none ∧
      restored head.cells (some (head.folds.flatMap (·.ops))) (· = 1) 3 = true ∧
      restored head.cells none (· = 1) 3 = false) := by decide

/-- The evaluation's case: typed, then deleted. The device that held the character is handed its delete, and
one that never did the documents. A mark's value written over is the same. -/
theorem taken_unhanded :
    handed_folds [some [.insert 7 83], some [.delete 7]] = none ∧
    handed_folds [some [.delete 7], some [.insert 9 6]] = some [[.delete 7], [.insert 9 6]] ∧
    handed_folds [some [.mark 1 (some 83) [3]], some [.mark 1 (some 5) [3]]] = none := by decide

/-- A record that puts a character and takes it, as a correction after what was typed does, is handed to
nobody: no row ever held the character. -/
theorem corrected_unhanded : handed_folds [some [.insert 7 83, .delete 7]] = none := by decide

/-- A delete that came ahead of its insert: neither fold is handed. Nor is the second of two deletes of one
character, which costs a device behind it the documents once. -/
theorem ahead_unhanded :
    fits (fun _ => .absent) [.delete 7] = false ∧ fits (fun _ => .gone) [.insert 7 83] = false ∧
      fits (fun _ => .gone) [.delete 7] = false := by decide

/-- Handed though it met nothing, a mark on a character already gone hands over a value no page showed. -/
theorem sent_tells :
    whole [.mark 1 (some 83) [3]] = true ∧ after [.mark 1 (some 83) [3]] (fun _ => .gone) 3 = .gone ∧
      fits (fun _ => .gone) [.mark 1 (some 83) [3]] = false := ⟨by decide, rfl, by decide⟩

/-- Keyed apart, a delete does not find the insert it takes, so an op keyed before a re-key does not fit. -/
theorem renamed_tells :
    handed_folds [some [.insert 7 83], some [.delete 8]] = some [[.insert 7 83], [.delete 8]] := by decide

/-- A rich text's document of marks: the last id given a value, and the id on each character. -/
def painted (docs : Nat × List (Nat × Nat)) (fold : List Op) : Nat × List (Nat × Nat) :=
  fold.foldl (fun docs op => match op with
    | .mark _ (some _) ids => (docs.1 + 1, docs.2.filter (·.1 ∉ ids) ++ ids.map (·, docs.1 + 1))
    | .mark _ none ids => (docs.1, docs.2.filter (·.1 ∉ ids))
    | _ => docs) docs

/-- The design turned down, a kept mark rewritten without its value (E7's round 3 FIX): the device's text is
the deployment's and its documents are not, so a later answer of a shelf alone names values its chunk does
not. -/
theorem rewritten_parts :
    [[Op.mark 1 none [3]], [.mark 1 (some 5) [3]]].foldl painted (4, []) ≠
      [[Op.mark 1 (some 83) [3]], [.mark 1 (some 5) [3]]].foldl painted (4, []) := by decide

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
