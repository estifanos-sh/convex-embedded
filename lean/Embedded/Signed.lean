/-!
# Signed: a push bound by its admission row, without reading its session

`docs/spec/mutations/admission.yaml, Session, Bound, Partitioned, Unbound`,
`docs/spec/sync/auth/partitions.yaml, Principal`, `docs/spec/principles.yaml, Authorization`.

The writer's admission row keeps the session it was last bound under, and a push naming no
partition is bound by that row: its token's session must be the row's. A session's user never
changes (`user` is a function: Convex Auth inserts and deletes sessions, and never patches one), so
the same session is the same account. That is a premise of this model, read in Convex Auth 2.1.0:
its token names the session alone, so no stored user could be compared with it without the read. A
push that names its partition reads the session, and stamps it.

A handler runs before the crossing learns whose record it ran, so what an unbound run wrote must be
undone. `Undo` holds the three ways a push can end one: the nested call throws and the push answers
(`nested`), the whole push throws (`whole`, a push with no nested call), or the crossing only
answers (`kept`, which keeps what the handlers wrote).

- `foreign_none`: a push whose account is not the record's leaves the database as it was, whichever
  token it arrives under, whatever it names and however many records it holds. So changing account
  while a push is on the wire writes nothing.
- `device_own`: every write of a device's own push is under the account its record was made in.
- `plain_writes`: what a revoked session still writes, plain Convex writes too with that handler.
- `asked_live`: a push whose handler read its session settles a record only for a live session of
  the row's account, so a handler that finds its user gone, throwing or returning, consumes none.
- `told_live`: an answer carries a value, a receipt's and an error's too, and a push seals or moves
  a writer, only for a live session of the row's account.
- `ended_none`: a removed device writes nothing, its session live or not.
- `named_lands`, `retry_named`: a push the row does not bind lands on the next, which names its
  partition, so a second sign-in costs one push more and never stops the lane.
- `lone_free`: a push bound by its row reads no session.
- `old_*`: each choice replaced reaches its fault.

Not here: the fold, what a receipt holds, and the refusal a thrown handler files.
A push with no nested call cannot file that refusal in the transaction it undoes; its cost is a
separate question.
-/

namespace Embedded.Signed

/-- An account's partition, `none` signed out. -/
abbrev Key := Option Nat

/-- What a caller's token names: no one, a user of another provider, or a session. -/
inductive Token where
  | nobody
  | other (user : Nat)
  | session (id : Nat)
  deriving DecidableEq, Repr

def Token.id : Token → Option Nat
  | .session s => some s
  | _ => none

/-- The writer's admission row. -/
structure Row where
  identity : Key
  session : Option Nat
  ended : Bool := false
  through : Nat := 0
  deriving DecidableEq, Repr

structure Write where
  by_ : Token
  counter : Nat
  deriving DecidableEq, Repr

structure Db where
  dead : List Nat := []
  row : Option Row := none
  wrote : List Write := []
  deriving DecidableEq, Repr

/-- `named`: the partition it names. `checks`: its handlers ask for the signed-in user, reading the
session themselves or in a function they call, and throw without one, or where `quiet` return and
write as a guest; a push cannot see into a function its handler calls, so it holds every handler
that calls one of the application's or the auth component's as one that asked. `tells`: its answer would hold more than an outcome, a stamp, ids and seals, be it a
filed record's, a receipt's or a thrown handler's error, or it does what no handler asked: seals or
moves a writer, or files a keyring's roots. -/
structure Push where
  named : Option Key := none
  first : Nat := 0
  count : Nat := 1
  carried : Bool := false
  checks : Bool := false
  quiet : Bool := false
  tells : Bool := false
  deriving DecidableEq, Repr

inductive Undo where
  | nested | whole | kept
  deriving DecidableEq, Repr

structure Rule where
  undo : Undo := .nested
  /-- The row's session must be the token's. -/
  compares : Bool := true
  /-- A push that tells reads the session first. -/
  gates : Bool := true
  /-- A carried push leaves the row's session alone. -/
  keeps : Bool := true
  /-- A push whose handler read the session is held to that read. -/
  holds : Bool := true
  deriving DecidableEq, Repr

/-- The rules that undo an unbound run. -/
def Rule.sound (r : Rule) : Prop :=
  r.undo ≠ .kept ∧ r.compares = true ∧ r.gates = true ∧ r.holds = true

inductive Answer where
  | unbound
  | refused
  | resent
  | ended
  | filed
  deriving DecidableEq, Repr

structure Served where
  answer : Answer
  db : Db
  told : Bool := false
  reads : Nat := 0
  deriving DecidableEq, Repr

/-- Whom the auth component answers for a token now. -/
def principal (user : Nat → Nat) (db : Db) : Token → Key
  | .nobody => none
  | .other u => some u
  | .session s => if s ∈ db.dead then none else some (user s)

/-- The account a push is bound as, `none` where it is not. -/
def bind (r : Rule) (user : Nat → Nat) (db : Db) (t : Token) (p : Push) : Option Key :=
  match p.named, db.row with
  | some k, none => if principal user db t = k then some k else none
  | some k, some row => if principal user db t = k ∧ row.identity = k then some k else none
  | none, none => none
  | none, some row =>
    match t with
    | .session s => if row.session = some s ∨ r.compares = false then some row.identity else none
    | _ => if principal user db t = row.identity then some row.identity else none

def ran (t : Token) (p : Push) : List Write :=
  (List.range p.count).map fun i => { by_ := t, counter := p.first + i }

/-- The handlers write, where they do not throw. -/
def handled (user : Nat → Nat) (db : Db) (t : Token) (p : Push) : List Write :=
  if p.checks ∧ ¬p.quiet ∧ principal user db t = none then [] else ran t p

/-- What stands once a push is not filed. -/
def undone (r : Rule) (user : Nat → Nat) (db : Db) (t : Token) (p : Push) : Db :=
  match r.undo with
  | .kept => { db with wrote := db.wrote ++ handled user db t p }
  | _ => db

def stamped (r : Rule) (db : Db) (t : Token) (p : Push) (k : Key) : Row :=
  match db.row with
  | none => { identity := k, session := if p.carried ∧ r.keeps then none else t.id }
  | some row =>
    if p.named.isSome ∧ ¬(p.carried ∧ r.keeps) then { row with session := t.id } else row

def serve (r : Rule) (user : Nat → Nat) (db : Db) (t : Token) (p : Push) : Served :=
  let reads := if t.id.isSome ∧ (p.named.isSome ∨ p.checks ∨ (p.tells ∧ r.gates)) then 1 else 0
  match bind r user db t p with
  | none => { answer := .unbound, db := undone r user db t p, reads }
  | some k =>
    let row := stamped r db t p k
    if row.ended then { answer := .ended, db, reads }
    else if (p.tells ∧ r.gates ∨ p.checks ∧ r.holds) ∧ principal user db t ≠ k then
      { answer := .unbound, db := undone r user db t p, reads }
    else if row.through ≠ p.first then { answer := .resent, db, reads, told := p.tells }
    else if p.checks ∧ ¬p.quiet ∧ principal user db t = none then
      { answer := .refused, reads, told := p.tells,
        db := { db with row := some { row with through := p.first + p.count } } }
    else
      { answer := .filed, told := p.tells, reads,
        db := { db with
          row := some { row with through := p.first + p.count }
          wrote := db.wrote ++ ran t p } }

/-! ## Every database a run reaches -/

/-- `t` is `k`'s: its live principal, or a session of that user since revoked. -/
def Own (user : Nat → Nat) (db : Db) (t : Token) (k : Key) : Prop :=
  principal user db t = k ∨ ∃ s, t = .session s ∧ k = some (user s)

/-- A row's session is a session of the row's account, or one that was dead as it was stamped. -/
def Inv (user : Nat → Nat) (db : Db) : Prop :=
  ∀ row s, db.row = some row → row.session = some s → Own user db (.session s) row.identity

inductive Event where
  | revoke (s : Nat)
  | retire
  | push (t : Token) (p : Push)

def step (r : Rule) (user : Nat → Nat) (db : Db) : Event → Db
  | .revoke s => { db with dead := s :: db.dead }
  | .retire => { db with row := db.row.map ({ · with ended := true }) }
  | .push t p => (serve r user db t p).db

theorem principal_live {user : Nat → Nat} {db : Db} {s : Nat} {k : Key}
    (h : principal user db (.session s) = k) : k = none ∨ k = some (user s) := by
  simp only [principal] at h
  split at h <;> simp_all

theorem bind_own {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {k : Key}
    (hr : r.compares = true) (hi : Inv user db) (h : bind r user db t p = some k) :
    Own user db t k := by
  unfold bind at h
  split at h
  · split at h <;> simp_all [Own]
  · split at h <;> simp_all [Own]
  · simp at h
  · rename_i row _ hrow
    split at h
    · split at h
      · rename_i s hs
        simp only [hr, Bool.true_eq_false, or_false] at hs
        simp only [Option.some.injEq] at h
        exact h ▸ hi row s hrow hs
      · simp at h
    · split at h <;> simp_all [Own]

theorem bind_row {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {k : Key} {row : Row}
    (hrow : db.row = some row) (h : bind r user db t p = some k) : row.identity = k := by
  unfold bind at h
  simp only [hrow] at h
  repeat' split at h
  all_goals simp_all

theorem stamped_identity {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {k : Key}
    (h : bind r user db t p = some k) : (stamped r db t p k).identity = k := by
  unfold stamped
  split
  · rfl
  · rename_i row hrow
    have := bind_row hrow h
    split <;> exact this

theorem own_dead {user : Nat → Nat} {db : Db} {s u : Nat} {k : Key}
    (h : Own user db (.session s) k) : Own user { db with dead := u :: db.dead } (.session s) k := by
  rcases h with h | h
  · rcases principal_live h with rfl | rfl
    · left
      unfold principal at h ⊢
      split at h <;> simp_all
    · exact .inr ⟨s, rfl, rfl⟩
  · exact .inr h

theorem own_db {user : Nat → Nat} {db e : Db} {t : Token} {k : Key} (hd : db.dead = e.dead)
    (h : Own user db t k) : Own user e t k := by
  unfold Own principal at h ⊢
  cases t <;> simp_all

theorem stamped_own {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {k : Key} {s : Nat}
    (hr : r.compares = true) (hi : Inv user db) (h : bind r user db t p = some k)
    (hs : (stamped r db t p k).session = some s) : Own user db (.session s) k := by
  have own := bind_own hr hi h
  have token : t.id = some s → t = .session s := by cases t <;> simp [Token.id]
  unfold stamped at hs
  split at hs
  · split at hs
    · simp at hs
    · exact token hs ▸ own
  · rename_i row hrow
    split at hs
    · exact token hs ▸ own
    · exact bind_row hrow h ▸ hi row s hrow hs

theorem undone_same {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push}
    (h : r.undo ≠ .kept) : undone r user db t p = db := by
  unfold undone
  cases hu : r.undo <;> simp_all

theorem filed_inv {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {k : Key}
    (hr : r.compares = true) (hi : Inv user db) (hb : bind r user db t p = some k) (n : Nat)
    (w : List Write) :
    Inv user { db with row := some { stamped r db t p k with through := n }, wrote := w } := by
  intro row s hrow hs
  simp only [Option.some.injEq] at hrow
  subst hrow
  have h : Own user db (.session s) k := stamped_own hr hi hb hs
  have e := stamped_identity hb
  simp only [e]
  exact own_db (e := { db with row := _, wrote := w }) rfl h

theorem serve_inv {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} (hr : r.sound)
    (hi : Inv user db) : Inv user (serve r user db t p).db := by
  obtain ⟨hu, hc, -⟩ := hr
  unfold serve
  cases hb : bind r user db t p with
  | none => simpa [undone_same hu] using hi
  | some k =>
    dsimp only
    split
    · exact hi
    · split
      · simpa [undone_same hu] using hi
      · split
        · exact hi
        · split
          · exact filed_inv hc hi hb _ _
          · exact filed_inv hc hi hb _ _

theorem step_inv {r : Rule} {user : Nat → Nat} {db : Db} {e : Event} (hr : r.sound)
    (hi : Inv user db) : Inv user (step r user db e) := by
  cases e with
  | revoke u => intro row s hrow hs; exact own_dead (hi row s hrow hs)
  | retire =>
    intro row s hrow hs
    simp only [step, Option.map_eq_some_iff] at hrow
    obtain ⟨old, ho, rfl⟩ := hrow
    exact own_db rfl (hi old s ho hs)
  | push t p => exact serve_inv hr hi

theorem run_inv {r : Rule} {user : Nat → Nat} (hr : r.sound) (es : List Event) :
    Inv user (es.foldl (step r user) {}) := by
  suffices ∀ db, Inv user db → Inv user (es.foldl (step r user) db) from
    this {} (by intro _ _ h; simp at h)
  induction es with
  | nil => exact fun _ h => h
  | cons e es ih => exact fun db h => ih _ (step_inv hr h)

/-! ## What the design holds -/

/-- A push whose caller is not the row's account changes nothing at all. -/
theorem foreign_none {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {row : Row}
    (hr : r.sound) (hi : Inv user db) (hrow : db.row = some row)
    (hf : ¬Own user db t row.identity) : (serve r user db t p).db = db ∧
      (serve r user db t p).answer = .unbound := by
  have hb : bind r user db t p = none := by
    cases hb : bind r user db t p with
    | none => rfl
    | some k => exact absurd (bind_row hrow hb ▸ bind_own hr.2.1 hi hb) hf
  simp [serve, hb, undone_same hr.1]

/-- A replica no push has bound yet: one naming another account than its caller's changes nothing. -/
theorem foreign_first {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {k : Key}
    (hr : r.sound) (hrow : db.row = none) (hn : p.named = some k)
    (hf : principal user db t ≠ k) : (serve r user db t p).db = db := by
  simp [serve, bind, hrow, hn, hf, undone_same hr.1]

/-- A device names the partition its records were made in (`author`), or none once the row was
bound to it. Whatever token its push runs under, what it writes is that account's. -/
theorem device_own {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {author : Key}
    (hr : r.sound) (hi : Inv user db)
    (hp : p.named = some author ∨ ∃ row, db.row = some row ∧ row.identity = author)
    (hw : (serve r user db t p).db.wrote ≠ db.wrote) : Own user db t author := by
  cases hb : bind r user db t p with
  | none => simp [serve, hb, undone_same hr.1] at hw
  | some k =>
    have own := bind_own hr.2.1 hi hb
    rcases hp with hn | ⟨row, hrow, rfl⟩
    · have : k = author := by
        unfold bind at hb
        simp only [hn] at hb
        repeat' split at hb
        all_goals simp_all
      exact this ▸ own
    · exact bind_row hrow hb ▸ own

/-- A push with no nested call, thrown whole, leaves what the nested call's rollback leaves. -/
theorem whole_same {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} :
    serve { r with undo := .whole } user db t p = serve { r with undo := .nested } user db t p :=
  rfl

/-- Plain Convex's run of the same handlers under the same token. -/
def plain (user : Nat → Nat) (db : Db) (t : Token) (p : Push) : List Write :=
  handled user db t p

/-- Whoever pushes, revoked or not, writes nothing or what plain Convex would write. -/
theorem plain_writes {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push}
    (hr : r.sound) : (serve r user db t p).db.wrote = db.wrote ∨
      (serve r user db t p).db.wrote = db.wrote ++ plain user db t p := by
  unfold serve
  cases bind r user db t p with
  | none => left; simp [undone_same hr.1]
  | some k =>
    dsimp only
    split
    · exact .inl rfl
    · split
      · left; simp [undone_same hr.1]
      · split
        · exact .inl rfl
        · split
          · exact .inl rfl
          · rename_i hc
            right
            simp only [plain, handled, hc, reduceIte]

/-- An answer carries a value only to a caller the auth component names as the row's account now. -/
theorem told_live {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {row : Row}
    (hr : r.sound) (hrow : db.row = some row) (h : (serve r user db t p).told = true) :
    principal user db t = row.identity := by
  unfold serve at h
  cases hb : bind r user db t p with
  | none => simp [hb] at h
  | some k =>
    simp only [hb] at h
    have := bind_row hrow hb
    have hg := hr.2.2.1
    repeat' split at h
    all_goals simp_all

/-- A push whose handler read its session settles a record, filed or refused, only for a live
session of the row's account: a handler that finds its user gone, throwing or not, leaves the
record queued. -/
theorem asked_live {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {row : Row}
    (hr : r.sound) (hrow : db.row = some row) (hc : p.checks = true)
    (h : (serve r user db t p).answer = .filed ∨ (serve r user db t p).answer = .refused) :
    principal user db t = row.identity := by
  unfold serve at h
  cases hb : bind r user db t p with
  | none => simp [hb] at h
  | some k =>
    simp only [hb] at h
    have := bind_row hrow hb
    have hh := hr.2.2.2
    repeat' split at h
    all_goals simp_all

/-- A removed device writes nothing, whoever's session it holds. -/
theorem ended_none {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {row : Row}
    (hr : r.sound) (hrow : db.row = some row) (he : row.ended = true) :
    (serve r user db t p).db = db := by
  unfold serve
  cases bind r user db t p with
  | none => simp [undone_same hr.1]
  | some k =>
    have : (stamped r db t p k).ended = true := by
      unfold stamped; simp only [hrow]; split <;> exact he
    simp [this]

/-- A push naming its account, live, lands whatever session the row holds. -/
theorem named_lands {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {row : Row}
    (hrow : db.row = some row) (hn : p.named = some row.identity)
    (hl : principal user db t = row.identity) (he : row.ended = false)
    (hf : row.through = p.first) (hc : p.checks = true → row.identity ≠ none) :
    (serve r user db t p).answer = .filed := by
  have hb : bind r user db t p = some row.identity := by simp [bind, hrow, hn, hl]
  have h1 : (stamped r db t p row.identity).ended = false := by
    unfold stamped; simp only [hrow]; split <;> exact he
  have h2 : (stamped r db t p row.identity).through = p.first := by
    unfold stamped; simp only [hrow]; split <;> exact hf
  unfold serve
  simp only [hb, h1, h2, hl]
  cases h : p.checks <;> simp_all

/-- An `unbound` answer, for its account or for its session's end, leaves no trace. -/
theorem unbound_same {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} (hr : r.sound)
    (hu : (serve r user db t p).answer = .unbound) : (serve r user db t p).db = db := by
  unfold serve at hu ⊢
  cases hb : bind r user db t p with
  | none => simp [undone_same hr.1]
  | some k =>
    simp only [hb] at hu ⊢
    split at hu
    · simp at hu
    · split at hu
      · rename_i he ht
        simp only [ite_eq_right he, ite_eq_left ht, undone_same hr.1]
      · split at hu
        · simp at hu
        · split at hu <;> simp at hu

/-- A push the row does not bind left everything as it was, so its resend naming the account
lands: two pushes at most, no lane stopped. -/
theorem retry_named {r : Rule} {user : Nat → Nat} {db : Db} {t : Token} {p : Push} {row : Row}
    (hr : r.sound) (hrow : db.row = some row) (hl : principal user db t = row.identity)
    (he : row.ended = false) (hf : row.through = p.first)
    (hc : p.checks = true → row.identity ≠ none)
    (hu : (serve r user db t p).answer = .unbound) :
    (serve r user (serve r user db t p).db t { p with named := some row.identity }).answer =
      .filed := by
  have same := unbound_same hr hu
  rw [same]
  exact named_lands hrow rfl hl he hf hc

/-- Once a named push has stamped its session, the next names nothing, is bound, and reads no
session, unless its handler asks for the user or its answer carries a value. -/
theorem lone_free {r : Rule} {user : Nat → Nat} {db : Db} {s : Nat} {p : Push} {row : Row}
    (hrow : db.row = some row) (hs : row.session = some s) (he : row.ended = false)
    (hf : row.through = p.first) (hn : p.named = none) (hc : p.checks = false)
    (ht : p.tells = false) :
    (serve r user db (.session s) p).answer = .filed ∧
      (serve r user db (.session s) p).reads = 0 := by
  have hb : bind r user db (.session s) p = some row.identity := by simp [bind, hrow, hn, hs]
  simp [serve, hb, stamped, hrow, hn, he, hf, hc, ht]

/-! ## Traces: Ada is user 1 with sessions 10 and 11, Bob is user 2 with session 20 -/

def user : Nat → Nat := (· / 10)

def go (r : Rule) (es : List Event) : Db := es.foldl (step r user) {}

def ada : Event := .push (.session 10) { named := some (some 1) }

/-- Ada's unnamed push runs as Bob: her device changed account while it was on the wire. -/
def switched : List Event := [ada, .push (.session 20) { first := 1, count := 3 }]

/-- On main the crossing answers `unbound` and Bob's run of Ada's three records stays. -/
theorem old_kept : (go { undo := .kept } switched).wrote.length = 4 := by decide

theorem new_switched :
    go {} switched = go {} [ada] ∧ go { undo := .whole } switched = go { undo := .whole } [ada] := by
  decide

/-- The same push naming Ada's partition. -/
theorem new_switched_named :
    go {} [ada, .push (.session 20) { first := 1, named := some (some 1) }] = go {} [ada] := by
  decide

/-- Trusting the row without comparing sessions, Bob writes as Ada. -/
theorem old_uncompared : (go { compares := false } switched).wrote.length = 4 := by decide

/-- A revoked session whose handler does not ask for the user writes, as on plain Convex; one whose
handler asks does not; neither is told a value; and once Ada signs in again, neither writes. -/
theorem new_revoked :
    (go {} [ada, .revoke 10, .push (.session 10) { first := 1 }]).wrote.length = 2 ∧
    (go {} [ada, .revoke 10, .push (.session 10) { first := 1, checks := true }]).wrote.length = 1 ∧
    (go {} [ada, .revoke 10, .push (.session 10) { first := 1, tells := true }]).wrote.length = 1 ∧
    (go {} [ada, .revoke 10, .push (.session 11) { first := 1, named := some (some 1) },
      .push (.session 10) { first := 2 }]).wrote.length = 2 := by decide

/-- A handler that finds no user and returns, writing as a guest: a push not held to the session
its handler read settles the record under a session that is gone; held to it, nothing moves. -/
theorem old_quiet :
    (go { holds := false } [ada, .revoke 10,
      .push (.session 10) { first := 1, checks := true, quiet := true }]).wrote.length = 2 := by
  decide

theorem new_quiet :
    go {} [ada, .revoke 10, .push (.session 10) { first := 1, checks := true, quiet := true }] =
      go {} [ada, .revoke 10] := by decide

/-- Ada's push, sent again under her revoked session: the receipt is answered only where it holds no
value. -/
theorem new_replayed :
    (serve {} user (go {} [ada, .revoke 10]) (.session 10) {}).answer = .resent ∧
    (serve {} user (go {} [ada, .revoke 10]) (.session 10) { tells := true }).answer = .unbound ∧
    (serve { gates := false } user (go {} [ada, .revoke 10]) (.session 10)
      { tells := true }).told = true := by decide

/-- The row is one writer's: Ada signing in on another device stamps that device's row, not this. -/
theorem revoked_until_stamped :
    (go {} [ada, .revoke 10, .push (.session 10) { first := 1 }]).wrote.length = 2 := by decide

/-- Without the gate, a revoked session's answer carries a value. -/
theorem old_ungated :
    (serve { gates := false } user (go {} [ada, .revoke 10]) (.session 10)
      { first := 1, tells := true }).told = true := by decide

/-- Ada's second sign-in: the unnamed push is not bound, the named one lands, the next is free. -/
theorem new_resigned :
    (serve {} user (go {} [ada]) (.session 11) { first := 1 }).answer = .unbound ∧
    (serve {} user (go {} [ada, .push (.session 11) { first := 1, named := some (some 1) }])
      (.session 11) { first := 2 }) =
      { answer := .filed, reads := 0,
        db := go {} [ada, .push (.session 11) { first := 1, named := some (some 1) },
          .push (.session 11) { first := 2 }] } := by decide

/-- Ada's other device carries this one's record under its own session. Stamping that session, the
row no longer binds this device's next push; left alone, it does. -/
def carried : List Event :=
  [ada, .push (.session 11) { first := 1, named := some (some 1), carried := true }]

theorem old_restamped :
    (serve { keeps := false } user (go { keeps := false } carried) (.session 10)
      { first := 2 }).answer = .unbound := by decide

theorem new_carried :
    (serve {} user (go {} carried) (.session 10) { first := 2 }).answer = .filed := by decide

end Embedded.Signed
