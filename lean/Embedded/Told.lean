/-!
docs/spec/fields/log.yaml, Prepared; docs/spec/sync/push.yaml, Resent; principles.Authorization: what a
push's answer tells of the texts its record holds. The application's run on the arguments as they were
sent decides: a text is prepared, handed or spoken of only once a run has written it.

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

structure Push (T : Type) where
  /-- Sent again, its device says, after `stale`. -/
  again : Bool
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

/-- A push of a record on its arguments as sent. -/
def first (app : App T) (p : Push T) (h : Field → Prep T) : Out T :=
  match app p.args (hand p h []) with
  | .threw e => ⟨.error e, none, 1⟩
  | .returned v w =>
    match owed p h [] w with
    | [] => file p h [] v w 1
    | o => ⟨(unfit h o).getD .stale, none, 1⟩

/-- Runs from the arguments as sent, each handed the head's text of the fields a run before it wrote.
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

def fits (h : Field → Prep T) (f : Field) : Bool := match h f with
  | .fits _ => true
  | _ => false

/-- A push of a record sent again: one run on the head's texts, which files where it wrote every text
it was handed, and otherwise the runs from the arguments as sent. -/
def second (app : App T) (p : Push T) (h : Field → Prep T) : Out T :=
  let from_ := fun runs => settle app p h p.held.length [] runs
  if p.held.all (fits h) then
    match app p.args (hand p h p.held) with
    | .returned v w => if p.held.all w then file p h p.held v w 1 else from_ 1
    | .threw _ => from_ 1
  else from_ 0

def push (app : App T) (head : Head T) (p : Push T) : Out T :=
  if p.again then second app p (head p) else first app p (head p)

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

/-- A first push says the same whatever the fields its run on the arguments as sent did not write
hold: nothing of them is read. -/
theorem first_untold (app : App T) (p : Push T) (a b : Field → Prep T)
    (same : ∀ v w, app p.args p.sent = .returned v w → ∀ f, w f = true → a f = b f) :
    first app p a = first app p b := by
  have none_ : ∀ h : Field → Prep T, hand p h [] = p.sent := fun h => by funext f; simp [hand]
  unfold first
  rw [none_ a, none_ b]
  cases run : app p.args p.sent with
  | threw e => rfl
  | returned v w =>
    have s := same v w run
    have eq : owed p a [] w = owed p b [] w := by
      unfold owed
      rw [none_ a, none_ b]
      apply List.filter_congr
      intro f _
      by_cases wf : w f = true
      · rw [s f wf]
      · simp [wf]
    have un : unfit a (owed p b [] w) = unfit b (owed p b [] w) :=
      unfit_eq (H := fun f => w f = false) (fun f nf => s f (by simpa using nf)) _ (by
        intro f m; simp [owed] at m; simp [m.2.1])
    simp only [eq, file, none_ a, none_ b]
    cases o : owed p b [] w with
    | nil => rfl
    | cons f rest => rw [o] at un; simp only [un]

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

/-- What a push's answer says, which is all its caller hears: a refused run's count is not told. -/
theorem runs_untold {app : App T} {p : Push T} {h : Field → Prep T} :
    ∀ fuel on r s, (settle app p h fuel on r).answer = (settle app p h fuel on s).answer := by
  intro fuel
  induction fuel with
  | zero =>
    intro on r s
    unfold settle
    cases app p.args (hand p h on) with
    | threw e => rfl
    | returned v w =>
      dsimp only
      cases owed p h on w with
      | nil => rfl
      | cons f rest => dsimp only; cases unfit h (f :: rest) <;> rfl
  | succ n ih =>
    intro on r s
    unfold settle
    cases app p.args (hand p h on) with
    | threw e => rfl
    | returned v w =>
      dsimp only
      cases owed p h on w with
      | nil => rfl
      | cons f rest =>
        dsimp only
        cases unfit h (f :: rest) with
        | some told => rfl
        | none => exact ih _ _ _

/-- **No leak.** To a caller the application lets write none of `H`, no push says anything of what
`H` holds: whatever ops he spells, and whether or not he claims to be sent again. -/
theorem untold {H : Field → Prop} {app : App T} (barred : Barred app H) {a b : Head T}
    (twins : Twins H a b) (p : Push T) : (push app a p).answer = (push app b p).answer := by
  have same := twins p
  unfold push
  cases p.again with
  | false =>
    rw [ite_eq_right (by simp), ite_eq_right (by simp), first_untold app p (a p) (b p)]
    intro v w run f wf
    exact same f fun hf => by simp [barred _ _ _ _ run f hf] at wf
  | true =>
    rw [ite_eq_left rfl, ite_eq_left rfl]
    by_cases any : ∃ f ∈ p.held, H f
    · obtain ⟨f, m, hf⟩ := any
      have down : ∀ h : Field → Prep T, (second app p h).answer = (settle app p h p.held.length [] 0).answer := by
        intro h
        unfold second
        dsimp only
        split
        · split
          · rename_i v w run
            have : p.held.all w = false := by
              rw [List.all_eq_false]; exact ⟨f, m, by simp [barred _ _ _ _ run f hf]⟩
            rw [this]
            exact runs_untold _ _ _ _
          · exact runs_untold _ _ _ _
        · rfl
      rw [down, down, settle_untold barred same _ _ _ (by simp)]
    · have off : ∀ f ∈ p.held, ¬ H f := fun f m hf => any ⟨f, m, hf⟩
      have all : p.held.all (fits (a p)) = p.held.all (fits (b p)) := by
        rw [Bool.eq_iff_iff, List.all_eq_true, List.all_eq_true]
        constructor <;> intro x f m <;> simpa [fits, same f (off f m)] using x f m
      unfold second
      simp only [all, file, hand_eq same off, settle_untold barred same _ _ _ (by simp : ∀ f ∈ [], ¬ H f)]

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

/-- **Nothing is filed from an old text.** The run that lands was handed the head's text of every held
field it wrote, so what it computed of one, a count of its words, is the landed text's. -/
theorem lands_merged {app : App T} {head : Head T} {p : Push T} {w : Field → Bool}
    {texts : Field → T} (lands : (push app head p).lands = some (w, texts)) :
    ∀ f ∈ p.held, w f = true → head p f = .fits (texts f) := by
  unfold push at lands
  split at lands
  · unfold second at lands
    dsimp only at lands
    split at lands
    · rename_i all
      split at lands
      · split at lands
        · simp only [file, Option.some.injEq, Prod.mk.injEq] at lands
          obtain ⟨rfl, rfl⟩ := lands
          intro f m _
          have := List.all_eq_true.mp all f m
          unfold fits at this
          simp only [hand, m, ite_true]
          split at this <;> simp_all
        · exact settle_merged _ _ _ _ _ lands
      · exact settle_merged _ _ _ _ _ lands
    · exact settle_merged _ _ _ _ _ lands
  · unfold first at lands
    repeat' split at lands
    all_goals first
      | (simp at lands; done)
      | (rename_i none_; simp only [file, Option.some.injEq, Prod.mk.injEq] at lands
         obtain ⟨rfl, rfl⟩ := lands; exact file_merged none_)

omit [DecidableEq T] in
theorem as_sent (p : Push T) (h : Field → Prep T) : hand p h [] = p.sent := by funext f; simp [hand]

/-- **As Convex.** A handler that refuses the arguments as sent refuses the write, in its words. -/
theorem refuses {app : App T} {head : Head T} {p : Push T} {e : Nat} (plain : p.again = false)
    (threw : app p.args p.sent = .threw e) : (push app head p).answer = .error e := by
  simp [push, plain, first, as_sent, threw]

/-- A write nobody raced lands in its one run, as it was sent. -/
theorem unraced {app : App T} {head : Head T} {p : Push T} {v : Nat} {w : Field → Bool}
    (plain : p.again = false) (ran : app p.args p.sent = .returned v w)
    (still : ∀ f ∈ p.held, head p f = .fits (p.sent f)) :
    push app head p = ⟨.filed v (p.held.map w), some (w, p.sent), 1⟩ := by
  have : owed p (head p) [] w = [] := by
    unfold owed
    rw [List.filter_eq_nil_iff]
    intro f m
    simp [as_sent, still f m]
  simp [push, plain, first, as_sent, ran, this, file]

/-- **A raced write lands in one run of the push it is sent again in**, the first of its transaction,
so what it may read is what it could read unraced. -/
theorem raced {app : App T} {head : Head T} {p : Push T} {v : Nat} {w : Field → Bool}
    (again : p.again = true) (fit : p.held.all (fits (head p)) = true)
    (ran : app p.args (hand p (head p) p.held) = .returned v w) (all : p.held.all w = true) :
    (push app head p).lands = some (w, hand p (head p) p.held) ∧ (push app head p).runs = 1 := by
  simp [push, again, second, fit, ran, all, file]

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

/-- **It ends.** A record sent again is never told `stale`, so no record is sent a third time for it,
and its runs are at most two and one for each text it holds: three where it holds one. -/
theorem ends {app : App T} {head : Head T} {p : Push T} (again : p.again = true) :
    (push app head p).answer ≠ .stale ∧ (push app head p).runs ≤ p.held.length + 2 := by
  have at_ : left p [] = p.held.length := by simp [left]
  have s := fun runs => settle_ends (app := app) (p := p) (h := head p) p.held.length [] runs (by omega)
  simp only [push, again, ite_true, second]
  repeat' split
  all_goals first
    | exact ⟨(s _).1, by have := (s 1).2; have := (s 0).2; omega⟩
    | simp [file]

theorem once {app : App T} {head : Head T} {p : Push T} (plain : p.again = false) :
    (push app head p).runs = 1 := by
  simp only [push, plain, first]
  repeat' split
  all_goals first | rfl | simp_all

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
def his (again : Bool) : Push Nat := ⟨again, 8, [0], fun _ => 8, 0⟩
def quiet : Head Nat := fun _ _ => .fits 8
def typed : Head Nat := fun _ _ => .fits 14
def seededAgain : Head Nat := fun _ _ => .rekey

/-- Main's: the text is prepared and compared before the run's error is read, and a record that says it
was sent again is run on the head's text. -/
def today (app : App Nat) (head : Head Nat) (p : Push Nat) : Answer :=
  match unfit (head p) p.held with
  | some told => told
  | none =>
    if p.again then
      match app p.args (hand p (head p) p.held) with
      | .threw e => .error e
      | .returned v w => .filed v (p.held.map w)
    else if p.held.any fun f => !(head p f == .fits (p.sent f)) then .stale
    else match app p.args p.sent with
      | .threw e => .error e
      | .returned v w => .filed v (p.held.map w)

/-- `barred stale`, `barred outside`, `barred claimed`. -/
theorem today_tells :
    today member typed (his false) = .stale ∧ today member quiet (his false) = .error notMember ∧
    today member seededAgain (his false) = .rekey ∧
    today member typed (his true) = .error tooLong ∧
    today member quiet (his true) = .error notMember := by decide

/-- Running every record on the head's text, with no `stale`, tells its length. -/
def prepared (app : App Nat) (head : Head Nat) (p : Push Nat) : Answer :=
  match app p.args (hand p (head p) p.held) with
  | .threw e => .error e
  | .returned v w => .filed v (p.held.map w)

theorem prepared_tells :
    prepared member typed (his false) = .error tooLong ∧
    prepared member quiet (his false) = .error notMember := by decide

/-- A writer the application lets in, whose handler files the length of the text it was handed. -/
def counted (_ : Nat) (texts : Field → Nat) : Run := .returned (texts 0) fun _ => true

/-- Dropping the comparison files the length of a text that never stood. -/
theorem uncompared_wrong :
    counted 0 (his false).sent = .returned 8 (fun _ => true) ∧ typed (his false) 0 = .fits 14 :=
  ⟨rfl, rfl⟩

/-- Two texts, the second barred, and a first that is refused unless another's typing has reached it. -/
def both (_ : Nat) (texts : Field → Nat) : Run :=
  if texts 0 ≤ 8 then .threw tooLong else .returned 0 fun f => f == 0

/-- Filing the run on the head's texts where it wrote every *moved* one tells whether the second moved. -/
def movedOnly (app : App Nat) (head : Head Nat) (p : Push Nat) : Answer :=
  match app p.args (hand p (head p) p.held) with
  | .returned v w =>
    if p.held.all fun f => w f || head p f == .fits (p.sent f) then .filed v (p.held.map w)
    else (settle app p (head p) p.held.length [] 1).answer
  | .threw _ => (settle app p (head p) p.held.length [] 1).answer

def two : Push Nat := ⟨true, 8, [0, 1], fun _ => 8, 0⟩
def firstMoved : Head Nat := fun _ f => if f = 0 then .fits 14 else .fits 8

theorem moved_only_tells :
    movedOnly both firstMoved two = .filed 0 [true, false] ∧ movedOnly both typed two = .error tooLong ∧
    (push both firstMoved two).answer = (push both typed two).answer := by decide

/-- **What the rule does not close.** A writer the application lets write a text no query shows him is
told that it moved, and handed what his handler makes of it. -/
theorem writer_told :
    (push counted typed (his false)).answer = .stale ∧
    (push counted quiet (his false)).answer = .filed 8 [true] ∧
    (push counted typed (his true)).answer = .filed 14 [true] := by decide

/-- A follow under a capability kept past its reader's last page (docs/spec/fields/disclosure.yaml,
Capability): `true` is `renew`, answered where the value is not the page's or the field's head, which
only a field with a log has, moved past the page. -/
def follow (page : Nat × Nat) (value : Nat) (head : Option Nat) : Bool :=
  value != page.2 || head.any (· > page.1)

/-- No run of the application stands in it: a former reader learns that the text moved. -/
theorem follow_tells : follow (5, 8) 8 (some 5) = false ∧ follow (5, 8) 14 (some 6) = true := by decide

/-- A field with a log tells him once: moved past his page, it answers `renew` for good. -/
theorem follow_once {page : Nat × Nat} {value at_ later value' : Nat} (moved : at_ > page.1)
    (after : at_ ≤ later) :
    follow page value (some at_) = true ∧ follow page value' (some later) = true := by
  simp only [follow, Option.any_some, Bool.or_eq_true, decide_eq_true_eq]
  omega

/-- One without a log, written only outside Embedded, tells him each time it leaves the page's value
and comes back to it. -/
theorem follow_again : [8, 14, 8].map (follow (5, 8) · none) = [false, true, false] := by decide

/-- The rule, on the pushes `today_tells` tells apart. -/
theorem rule_tells_none : ∀ again,
    (push member typed (his again)).answer = (push member quiet (his again)).answer ∧
    (push member seededAgain (his again)).answer = (push member quiet (his again)).answer := by decide

end Embedded.Told
