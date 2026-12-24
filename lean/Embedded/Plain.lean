/-!
# A page that reads nothing a reset clears

The model of a page's read that calls the component only for state a reset clears
(`docs/spec/sync/pages.yaml`, Sealed, Reduced; `docs/spec/sync/reset.md`, Refused, Epoch). Such a
page refuses while a reset runs. A plain page seals no field, states no file and signs no chunk, so
it reads the application's rows, and of the component only the pairs of ids a row's lineage names
(`insertions`, `mints`), which a reset keeps, and answers through a reset, as a plain Convex query
does.

Convex answers a session's queries in one transition at one snapshot, the standing identity read
among them. A device files a page only once an identity read was accepted, and empties its store
where that read names another epoch. The order inside a transition is left open: the pages may be
filed before the epoch is read, the process may end between the two (`torn`), and a transition may
be heard while the identity read is being subscribed again (`lone`).

- In every history, a store an identity read left standing holds answers of its own epoch alone
  (`stood`): no answer, plain or not, is kept past an epoch change.
- No answer in any store read cleared state while a reset ran (`whole`).
- An accepted device files a plain page during a reset (`through`), and a reset refuses only pages
  that read what it clears (`refused_clears`).
- A plain read makes no crossing and reads no document beside the handler's (`plain_free`).

`Design` names the three things this rests on. Without any one of them a store is left wrong:
a page that reads cleared state unchecked (`unchecked`), a device that reads the epoch only once a
page is refused (`unsubscribed`), and one that files a page before its first accepted identity read
(`unwaited`).

What an answer holds is not modelled: that a plain one carries nothing a reset clears is read from
the code, table by table (`docs/spec/sync/reset.md`, Cleared, Kept). A reset writes an
application's row in one write, of its collaborative fields alone and what a settle places beside
them, and a page returning such a field is not plain. No query reads the keyrings, which a reset
files again: only a mutation asks an audience's root.
-/

namespace Embedded.Plain

structure Design where
  /-- A page that reads cleared state refuses while a reset runs. -/
  checked : Bool
  /-- The identity read stands subscribed, so every transition carries its answer. -/
  subscribed : Bool
  /-- A page is filed only once an identity read was accepted. -/
  waits : Bool

def built : Design := ⟨true, true, true⟩

structure Deployment where
  epoch : Nat
  resetting : Bool
deriving DecidableEq, Repr

/-- A filed answer: the epoch the deployment was in at the snapshot its transition was answered at,
whether a reset ran then, and whether it read state a reset clears. No answer names its epoch and
no call a page makes tells it: the device learns one from the identity read alone. -/
structure Answer where
  run : Nat
  resetting : Bool
  clears : Bool
deriving DecidableEq, Repr

structure Device where
  /-- The epoch the store replicates, none until an identity read named one. -/
  epoch : Option Nat
  held : List Answer
  /-- Whether this session accepted an identity read. -/
  accepted : Bool
deriving DecidableEq, Repr

structure World where
  dep : Deployment
  dev : Device
deriving DecidableEq, Repr

inductive Turn where
  | begin
  | finish
  /-- A transition at one snapshot answering pages, each by whether it reads cleared state, and the
  identity read, heard before them or after. -/
  | hears (pages : List Bool) (first : Bool)
  /-- The process ends once a transition's pages are filed and before its identity is read. -/
  | torn (pages : List Bool)
  /-- A transition's pages, heard while the identity read is being subscribed again. -/
  | lone (pages : List Bool)
  /-- The session ends: a reload, or another token. -/
  | ends
deriving DecidableEq, Repr

def refuses (g : Design) (d : Deployment) (clears : Bool) : Bool :=
  g.checked && clears && d.resetting

def answered (g : Design) (d : Deployment) (pages : List Bool) : List Answer :=
  (pages.filter (fun p => !refuses g d p)).map (⟨d.epoch, d.resetting, ·⟩)

def Device.file (g : Design) (d : Deployment) (pages : List Bool) (v : Device) : Device :=
  if v.accepted || !g.waits then { v with held := answered g d pages ++ v.held } else v

/-- The identity read's answer. During a reset it names no epoch, and the read stays parked. -/
def Device.names (d : Deployment) (v : Device) : Device :=
  if d.resetting then v
  else match v.epoch with
    | none => { v with epoch := some d.epoch, accepted := true }
    | some e => if e = d.epoch then { v with accepted := true } else ⟨none, [], false⟩

def hearsIdentity (g : Design) (d : Deployment) (pages : List Bool) : Bool :=
  g.subscribed || pages.any (refuses g d)

def World.step (g : Design) (w : World) : Turn → World
  | .begin => { w with dep := { w.dep with resetting := true } }
  | .finish => if w.dep.resetting then { w with dep := ⟨w.dep.epoch + 1, false⟩ } else w
  | .hears pages first =>
    let named := fun v => if hearsIdentity g w.dep pages || !v.accepted
      then Device.names w.dep v else v
    let filed := Device.file g w.dep pages
    { w with dev := if first then filed (named w.dev) else named (filed w.dev) }
  | .torn pages => { w with dev := { w.dev.file g w.dep pages with accepted := false } }
  | .lone pages => { w with dev := w.dev.file g w.dep pages }
  | .ends => { w with dev := { w.dev with accepted := false } }

def World.run (g : Design) (w : World) (ts : List Turn) : World := ts.foldl (World.step g) w

def fresh : World := ⟨⟨0, false⟩, ⟨none, [], false⟩⟩

/-- What every reachable world holds. -/
structure Sound (w : World) : Prop where
  unread : w.dev.epoch = none → w.dev.held = [] ∧ w.dev.accepted = false
  behind : ∀ e, w.dev.epoch = some e → e ≤ w.dep.epoch
  runs : ∀ e, w.dev.epoch = some e → ∀ a ∈ w.dev.held, e ≤ a.run ∧ a.run ≤ w.dep.epoch
  whole : ∀ a ∈ w.dev.held, a.clears = true → a.resetting = false

theorem answered_run {g d pages a} (h : a ∈ answered g d pages) : a.run = d.epoch := by
  simp only [answered, List.mem_map] at h
  obtain ⟨_, _, rfl⟩ := h
  rfl

theorem answered_whole {d pages a} (h : a ∈ answered built d pages) :
    a.clears = true → a.resetting = false := by
  simp only [answered, List.mem_map, List.mem_filter] at h
  obtain ⟨p, ⟨_, hp⟩, rfl⟩ := h
  intro hc
  simp only at hc
  subst hc
  simpa [refuses, built] using hp

theorem file_sound {d v} (pages) (h : Sound ⟨d, v⟩) : Sound ⟨d, v.file built d pages⟩ := by
  by_cases ha : v.accepted
  · have hn : v.epoch ≠ none := fun hn => Bool.false_ne_true ((h.unread hn).2.symm.trans ha)
    rw [show v.file built d pages = { v with held := answered built d pages ++ v.held } by
      simp [Device.file, ha]]
    refine ⟨fun hx => absurd hx hn, h.behind, fun e he a hm => ?_, fun a hm => ?_⟩
    · rcases List.mem_append.1 hm with hm | hm
      · rw [answered_run hm]; exact ⟨h.behind e he, Nat.le_refl _⟩
      · exact h.runs e he a hm
    · rcases List.mem_append.1 hm with hm | hm
      · exact answered_whole hm
      · exact h.whole a hm
  · simpa [Device.file, ha, built] using h

theorem names_sound {d v} (h : Sound ⟨d, v⟩) : Sound ⟨d, v.names d⟩ := by
  unfold Device.names
  split
  · exact h
  · split
    · rename_i hn
      have := (h.unread hn).1
      simp only at this
      refine ⟨by simp, fun e he => ?_, fun e he a hm => ?_, fun a hm => ?_⟩ <;>
        simp_all
    · rename_i e he
      split
      · rename_i heq
        exact ⟨fun hn => by simp_all, h.behind, h.runs, h.whole⟩
      · exact ⟨fun _ => ⟨rfl, rfl⟩, by simp, by simp, by simp⟩

theorem ends_sound {d v} (h : Sound ⟨d, v⟩) : Sound ⟨d, { v with accepted := false }⟩ :=
  ⟨fun hn => ⟨(h.unread hn).1, rfl⟩, h.behind, h.runs, h.whole⟩

theorem step_sound (w : World) (t : Turn) (h : Sound w) : Sound (w.step built t) := by
  cases t with
  | begin => exact ⟨h.unread, h.behind, h.runs, h.whole⟩
  | finish =>
    simp only [World.step]
    split
    · exact ⟨h.unread, fun e he => Nat.le_succ_of_le (h.behind e he),
        fun e he a hm => ⟨(h.runs e he a hm).1, Nat.le_succ_of_le (h.runs e he a hm).2⟩, h.whole⟩
    · exact h
  | hears pages first =>
    simp only [World.step, hearsIdentity, built, Bool.true_or, ↓reduceIte]
    cases first
    · exact names_sound (file_sound pages h)
    · exact file_sound pages (names_sound h)
  | torn pages => exact ends_sound (file_sound pages h)
  | lone pages => exact file_sound pages h
  | ends => exact ends_sound h

theorem sound (ts : List Turn) : Sound (fresh.run built ts) := by
  suffices ∀ w, Sound w → Sound (w.run built ts) from
    this _ ⟨fun _ => ⟨rfl, rfl⟩, by simp [fresh], by simp [fresh], by simp [fresh]⟩
  induction ts with
  | nil => exact fun _ h => h
  | cons t ts ih => exact fun w h => ih _ (step_sound w t h)

/-- **No answer is kept past an epoch change.** Whatever came before, once a transition's identity
read leaves a store standing outside a reset, all it holds ran under the epoch it replicates. -/
theorem stood (ts : List Turn) (pages : List Bool) (first : Bool) :
    let w := (fresh.run built ts).step built (.hears pages first)
    w.dep.resetting = false → ∀ e, w.dev.epoch = some e →
      e = w.dep.epoch ∧ ∀ a ∈ w.dev.held, a.run = e := by
  intro w hr e he
  have hs : Sound w := step_sound _ _ (sound ts)
  have heq : e = w.dep.epoch := by
    revert hr he
    simp only [w, World.step, hearsIdentity, built, Bool.true_or, ↓reduceIte]
    intro hr
    cases first <;> simp only [Device.names, Device.file, hr, Bool.false_eq_true, ↓reduceIte] <;>
      intro he <;> split at he <;> simp_all <;> split at he <;> simp_all
  exact ⟨heq, fun a ha => Nat.le_antisymm (heq ▸ (hs.runs e he a ha).2) (hs.runs e he a ha).1⟩

/-- No answer in any store read cleared state while a reset ran. -/
theorem whole (ts : List Turn) : ∀ a ∈ (fresh.run built ts).dev.held,
    a.clears = true → a.resetting = false := (sound ts).whole

/-- A reset refuses only a page that reads what it clears. -/
theorem refused_clears (g : Design) (d : Deployment) (p : Bool) (h : refuses g d p = true) :
    p = true := by
  simp only [refuses, Bool.and_eq_true] at h
  exact h.1.2

/-- An accepted device files a plain page while a reset runs, whichever is heard first. -/
theorem through (w : World) (first : Bool) (hr : w.dep.resetting = true)
    (ha : w.dev.accepted = true) :
    ⟨w.dep.epoch, true, false⟩ ∈ (w.step built (.hears [false] first)).dev.held := by
  cases first <;>
    simp [World.step, hearsIdentity, built, Device.names, Device.file, answered, refuses, hr, ha]

/-- What a read adds to its handler's own: a crossing, and the stamp's row it reads. -/
def cost (clears : Bool) : Nat × Nat := if clears then (1, 1) else (0, 0)

theorem plain_free : cost false = (0, 0) := rfl

/-! ## Each design that leaves one out -/

/-- A page that states files unchecked files what it read as the reset cleared it. -/
theorem unchecked : (fresh.run ⟨false, true, true⟩ [.hears [] true, .begin, .hears [true] true]).dev
    = ⟨some 0, [⟨0, true, true⟩], true⟩ := by decide

/-- With the epoch read only once a page is refused, plain pages carry a store past a reset. -/
theorem unsubscribed : (fresh.run ⟨true, false, true⟩
    [.hears [false] true, .begin, .finish, .hears [false] true]).dev
    = ⟨some 0, [⟨1, false, false⟩, ⟨0, false, false⟩], true⟩ := by decide

/-- A page filed before the first accepted identity read is kept into the epoch it names. -/
theorem unwaited : (fresh.run ⟨true, true, false⟩ [.torn [false], .begin, .finish, .hears [] true]).dev
    = ⟨some 1, [⟨0, false, false⟩], true⟩ := by decide

end Embedded.Plain
