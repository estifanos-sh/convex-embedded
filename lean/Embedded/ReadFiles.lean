/-!
# A file reaches a device by what a query read and returned

The model of the rule that replaces `docs/spec/files/hosted.yaml, Rows`. A file is a row of
`_storage`: a run reads its document or asks for its URL, and the run's result may hold either. A
query's answer sends the document's metadata where the run read it and returned it whole, the
metadata, URL and bytes where the run asked for the URL and returned it, and says a file the run
read is gone only where its result names the file (`Run.sends`). A URL counts as returned where the
run asked for it and its result holds that string, whoever wrote it there: who holds a URL can fetch
its bytes. A device holds a file while a query it holds was sent it, or where it stored the file
itself, which it owes the deployment until its upload binds, deleted meanwhile or not (`Device`).

- An answer depends on a file no more than its result does: two deployments that differ only in
  files the run did not return, and lack the same of those its result names, give one answer
  (`blind`). A run that read a file and names it nowhere is sent nothing of it, there or gone
  (`unnamed_sends_nothing`); saying every file it read is gone would tell the device the id and the
  deletion of a file only a withheld row names (`asked_discloses`).
- A device holds a file's bytes only where it stored the file, or where a query it holds asked for
  the file's URL and returned it (`bytes_returned`), and its metadata only where one returned the
  document or the URL (`metadata_returned`).
- A URL a run returns without asking for it, a string some member wrote into a row, sends nothing
  (`pasted_sends_nothing`), and part of a document sends none of the rest (`part_sends_nothing`).
- A file leaves in the step that drops the last query sent it (`dropped`), and one an answer says is
  gone leaves in that answer's step (`gone_leaves`), save one this device still owes: the deployment
  lacks it because its upload has not bound. No step before that bind takes its bytes, its own
  delete included, for the record that stored it replays only over the uploaded file
  (`stored_stays`); a deleted one leaves as it binds (`deleted_leaves`).
- The rule before, every file a returned row names, gives a member who writes a file's id into a row
  of his own the file's bytes (`named_leaks`), and keeping only its digest in that row's fingerprint
  still tells him whether a guess at the file is right (`print_confirms`).
- An answer lists what it sends whole and its hash covers the list, so a device passes one whose hash
  it holds: what a query was sent changes no less than its hash does (`listed_whole`), where a hash
  over the result alone keeps the old file for a result that names it still (`result_misses`).
  Landing the answer a query holds already changes nothing (`landed_twice`).
- A sealed file's header names its sender by a handle, and an answer names the one vault the uploader
  filed that handle under, to a caller seated there: one seated nowhere is told the same whatever the
  vault (`unseated_blind`), and another account's record under the handle names none
  (`others_unnamed`). The vault is named only where the uploader was seated in it as the upload bound
  or after (`told_since`), so a removed member's file never opens as the vault's, which a lookup made
  with the answer alone would allow (`filed_alone_opens`). A seat is one in the vault's newest keyed
  root: the root a successor ended still seats whom the successor left out (`elder_seats`) and still
  takes his sender records (`elder_files`). It takes those of a member the successor kept too, whose
  file opens (`elder_kept`), so a record keeps whether the newest root seated its filer and not which
  root took it. One handle filed under two vaults names neither, though one of them seats him as it
  binds (`split_unnamed`).
- A sender the uploader has not filed yet names its vault once he does, for the record that files it
  waits for the upload (`docs/spec/files/upload.yaml, Order`): a vault made offline (`made_told`) and
  a member's first file under a new sender (`member_told`) both open, and one filed by nobody still
  seated stays sealed (`removed_unnamed`). The first record filed closes the question: no later one,
  and no removal, takes a name back (`names_stand`, `second_unread`). A held answer that read the
  uploader's first record and the caller's seat is the one a fresh run gives after every commit
  (`held_current`), so the vault appears in the commit that files the record; one that read the
  upload alone never shows it (`upload_alone_stale`).
-/

namespace Embedded.ReadFiles

/-- What a result holds of a file: its id, one key of its document, the whole document, its URL. -/
inductive Value where
  | id (file : Nat)
  | part (file : Nat)
  | document (file : Nat)
  | url (file : Nat)
  deriving DecidableEq

inductive Read where
  | document (file : Nat)
  | url (file : Nat)
  deriving DecidableEq

structure Run where
  reads : List Read
  result : List Value

/-- The digest of each file the deployment holds. -/
abbrev Deployment := Nat → Option Nat

/-- What an answer says of a file. -/
inductive Sent where
  | nothing
  | gone
  | described (digest : Nat)
  | served (digest : Nat)
  deriving DecidableEq

def Run.asked (run : Run) (file : Nat) : Prop :=
  .document file ∈ run.reads ∨ .url file ∈ run.reads

def Run.serves (run : Run) (file : Nat) : Prop :=
  .url file ∈ run.reads ∧ .url file ∈ run.result

def Run.describes (run : Run) (file : Nat) : Prop :=
  .document file ∈ run.reads ∧ .document file ∈ run.result

instance (run : Run) (file : Nat) : Decidable (run.asked file) := by
  unfold Run.asked; infer_instance
instance (run : Run) (file : Nat) : Decidable (run.serves file) := by
  unfold Run.serves; infer_instance
instance (run : Run) (file : Nat) : Decidable (run.describes file) := by
  unfold Run.describes; infer_instance

def Run.sends (run : Run) (held : Deployment) (file : Nat) : Sent :=
  match held file with
  | none => if run.asked file ∧ .id file ∈ run.result then .gone else .nothing
  | some digest =>
    if run.serves file then .served digest
    else if run.describes file then .described digest
    else .nothing

theorem blind (run : Run) (one two : Deployment)
    (returned : ∀ file, run.serves file ∨ run.describes file → one file = two file)
    (lacked : ∀ file, run.asked file → .id file ∈ run.result →
      (one file).isNone = (two file).isNone) :
    run.sends one = run.sends two := by
  funext file
  by_cases sent : run.serves file ∨ run.describes file
  · simp [Run.sends, returned file sent]
  · have ⟨serves, describes⟩ := not_or.mp sent
    by_cases asked : run.asked file ∧ .id file ∈ run.result
    · have := lacked file asked.1 asked.2
      cases h : one file <;> cases h' : two file <;>
        simp_all [Run.sends]
    · cases h : one file <;> cases h' : two file <;>
        simp [Run.sends, h, h', serves, describes, asked]

theorem unnamed_sends_nothing (run : Run) (held : Deployment) (file : Nat)
    (named : .id file ∉ run.result) (serves : ¬ run.serves file)
    (describes : ¬ run.describes file) :
    run.sends held file = .nothing := by
  cases h : held file <;> simp [Run.sends, h, named, serves, describes]

theorem pasted_sends_nothing (run : Run) (held : Deployment) (file : Nat)
    (unasked : ¬ run.asked file) : run.sends held file = .nothing := by
  have serves : ¬ run.serves file := fun h => unasked (.inr h.1)
  have describes : ¬ run.describes file := fun h => unasked (.inl h.1)
  cases h : held file <;> simp [Run.sends, h, unasked, serves, describes]

theorem part_sends_nothing (held : Deployment) (file digest : Nat)
    (holds : held file = some digest) :
    Run.sends ⟨[.document file], [.part file]⟩ held file = .nothing := by
  simp [Run.sends, holds, Run.serves, Run.describes]

/-- A query's last answer: the run that made it and what it sent. -/
structure Answer where
  run : Run
  sent : Nat → Sent

/-- A file this device stored: owed until its upload binds, `deleted` where its delete came first. -/
inductive Own where
  | none
  | owed
  | deleted
  | bound
  deriving DecidableEq

/-- The own state of a file once deleted: one not yet uploaded still uploads. -/
def Own.delete : Own → Own
  | .owed | .deleted => .deleted
  | .none | .bound => .none

def Own.bind : Own → Own
  | .owed => .bound
  | .deleted => .none
  | own => own

def Own.unsent (own : Own) : Prop := own = .owed ∨ own = .deleted

structure Device where
  /-- The last answer of each query it holds. -/
  queries : Nat → Option Answer
  own : Nat → Own
  /-- The files whose bytes it has installed. -/
  bytes : Nat → Prop

def empty : Device := ⟨fun _ => none, fun _ => .none, fun _ => False⟩

def Device.served (d : Device) (file : Nat) : Prop :=
  ∃ query answer digest, d.queries query = some answer ∧ answer.sent file = .served digest

def Device.described (d : Device) (file : Nat) : Prop :=
  d.served file ∨
    ∃ query answer digest, d.queries query = some answer ∧ answer.sent file = .described digest

inductive Event where
  | answer (query : Nat) (run : Run) (held : Deployment)
  | drop (query : Nat)
  | install (file : Nat)
  | store (file : Nat)
  | bind (file : Nat)
  | delete (file : Nat)

/-- The device keeps the bytes of each file it stored or a query it holds was served. -/
def Device.kept (d : Device) : Device :=
  { d with bytes := fun file => d.bytes file ∧ (d.own file ≠ .none ∨ d.served file) }

def step (d : Device) : Event → Device
  | .answer query run held =>
    let sent := run.sends held
    Device.kept
      { d with
        queries := fun q =>
          if q = query then some ⟨run, sent⟩
          else (d.queries q).map fun other =>
            { other with sent := fun file => if sent file = .gone then .gone else other.sent file }
        own := fun file => if sent file = .gone ∧ d.own file = .bound then .none else d.own file }
  | .drop query =>
    Device.kept { d with queries := fun q => if q = query then none else d.queries q }
  | .install file => { d with bytes := fun f => d.bytes f ∨ (f = file ∧ d.served file) }
  | .store file =>
    { d with
      own := fun f => if f = file then .owed else d.own f
      bytes := fun f => d.bytes f ∨ f = file }
  | .bind file =>
    Device.kept { d with own := fun f => if f = file then (d.own f).bind else d.own f }
  | .delete file =>
    Device.kept { d with own := fun f => if f = file then (d.own f).delete else d.own f }

def after (events : List Event) : Device := events.foldl step empty

/-- The run of each query it holds read and returned what its answer sent. -/
def Honest (d : Device) : Prop :=
  ∀ query answer, d.queries query = some answer → ∀ file,
    (∀ digest, answer.sent file = .served digest → answer.run.serves file) ∧
    (∀ digest, answer.sent file = .described digest → answer.run.describes file)

def Kept (d : Device) : Prop := ∀ file, d.bytes file → d.own file ≠ .none ∨ d.served file

theorem sends_honest (run : Run) (held : Deployment) (file : Nat) :
    (∀ digest, run.sends held file = .served digest → run.serves file) ∧
    (∀ digest, run.sends held file = .described digest → run.describes file) := by
  constructor <;> intro digest h <;> unfold Run.sends at h <;> split at h <;>
    (repeat' split at h) <;> simp_all

theorem step_honest (d : Device) (event : Event) (honest : Honest d) : Honest (step d event) := by
  intro query answer holds
  cases event with
  | answer q run held =>
    simp only [step, Device.kept] at holds
    split at holds
    · cases holds
      exact sends_honest run held
    · cases h : d.queries query with
      | none => simp [h] at holds
      | some other =>
        simp only [h, Option.map_some, Option.some.injEq] at holds
        subst holds
        intro file
        constructor <;> intro digest shown <;> dsimp only at shown <;> split at shown
        · cases shown
        · exact (honest query other h file).1 digest shown
        · cases shown
        · exact (honest query other h file).2 digest shown
  | drop q =>
    simp only [step, Device.kept] at holds
    split at holds
    · cases holds
    · exact honest query answer holds
  | install file => exact honest query answer holds
  | store file => exact honest query answer holds
  | bind file => exact honest query answer holds
  | delete file => exact honest query answer holds

theorem step_kept (d : Device) (event : Event) (kept : Kept d) : Kept (step d event) := by
  intro file has
  cases event with
  | answer q run held => exact has.2
  | drop q => exact has.2
  | delete f => exact has.2
  | bind f => exact has.2
  | install f =>
    rcases has with has | ⟨same, served⟩
    · exact kept file has
    · exact .inr (same ▸ served)
  | store f =>
    by_cases same : file = f
    · exact .inl (by simp [step, same])
    · exact (kept file (has.resolve_right same)).imp (by simp [step, same]) id

theorem after_inv (events : List Event) : Honest (after events) ∧ Kept (after events) := by
  suffices ∀ d, Honest d → Kept d → Honest (events.foldl step d) ∧ Kept (events.foldl step d) from
    this empty (fun _ _ h => by cases h) (fun _ h => h.elim)
  induction events with
  | nil => exact fun _ honest kept => ⟨honest, kept⟩
  | cons event rest ih =>
    exact fun d honest kept => ih _ (step_honest d event honest) (step_kept d event kept)

theorem bytes_returned (events : List Event) (file : Nat) (has : (after events).bytes file) :
    (after events).own file ≠ .none ∨
      ∃ query answer, (after events).queries query = some answer ∧ answer.run.serves file := by
  have ⟨honest, kept⟩ := after_inv events
  refine (kept file has).imp id ?_
  rintro ⟨query, answer, digest, holds, served⟩
  exact ⟨query, answer, holds, (honest query answer holds file).1 digest served⟩

theorem metadata_returned (events : List Event) (file : Nat) (has : (after events).described file) :
    ∃ query answer, (after events).queries query = some answer ∧
      (answer.run.serves file ∨ answer.run.describes file) := by
  have ⟨honest, _⟩ := after_inv events
  rcases has with ⟨query, answer, digest, holds, shown⟩ | ⟨query, answer, digest, holds, shown⟩
  · exact ⟨query, answer, holds, .inl ((honest query answer holds file).1 digest shown)⟩
  · exact ⟨query, answer, holds, .inr ((honest query answer holds file).2 digest shown)⟩

theorem dropped (d : Device) (query file : Nat) (unowned : d.own file = .none)
    (last : ∀ q answer digest, q ≠ query → d.queries q = some answer →
      answer.sent file ≠ .served digest) :
    ¬ (step d (.drop query)).bytes file := by
  rintro ⟨_, own | ⟨q, sent, digest, holds, served⟩⟩
  · exact own unowned
  · dsimp only at holds
    split at holds
    · cases holds
    · exact last q sent digest (by assumption) holds served

theorem gone_leaves (d : Device) (query file : Nat) (run : Run) (held : Deployment)
    (asked : run.asked file) (named : .id file ∈ run.result) (lacks : held file = none)
    (sent : ¬ (d.own file).unsent) :
    ¬ (step d (.answer query run held)).bytes file := by
  have gone : run.sends held file = .gone := by
    simp [Run.sends, lacks, asked, named]
  rintro ⟨_, own | ⟨q, sent, digest, holds, served⟩⟩
  · cases h : d.own file <;> simp_all [Own.unsent]
  · dsimp only at holds
    split at holds
    · cases holds
      simp [gone] at served
    · cases h : d.queries q with
      | none => simp [h] at holds
      | some other =>
        simp only [h, Option.map_some, Option.some.injEq] at holds
        subst holds
        simp [gone] at served

/-- The bytes of a file whose upload has not bound stay through every step, its delete included,
and it stays unsent until its upload binds. -/
theorem stored_stays (d : Device) (event : Event) (file : Nat) (unsent : (d.own file).unsent)
    (has : d.bytes file) (unbound : event ≠ .bind file) :
    (step d event).bytes file ∧ ((step d event).own file).unsent := by
  cases event with
  | answer q run held =>
    rcases unsent with own | own <;> simp [step, Device.kept, Own.unsent, own, has]
  | drop q => rcases unsent with own | own <;> simp [step, Device.kept, Own.unsent, own, has]
  | install f => exact ⟨.inl has, unsent⟩
  | store f =>
    refine ⟨.inl has, ?_⟩
    by_cases same : file = f
    · exact .inl (by simp [step, same])
    · simpa [step, same] using unsent
  | bind f =>
    have other : file ≠ f := fun same => unbound (same ▸ rfl)
    rcases unsent with own | own <;> simp [step, Device.kept, Own.unsent, own, has, other]
  | delete f =>
    by_cases same : file = f <;> rcases unsent with own | own <;>
      simp_all [step, Device.kept, Own.unsent, Own.delete]

/-- A file its device kept binds with its bytes there. -/
theorem owed_binds (d : Device) (file : Nat) (owed : d.own file = .owed) (has : d.bytes file) :
    (step d (.bind file)).bytes file ∧ (step d (.bind file)).own file = .bound := by
  simp [step, Device.kept, Own.bind, owed, has]

/-- A file deleted before its upload bound leaves as it binds, unless a query it holds was served
it. -/
theorem deleted_leaves (d : Device) (file : Nat) (deleted : d.own file = .deleted)
    (unserved : ¬ d.served file) :
    ¬ (step d (.bind file)).bytes file ∧ (step d (.bind file)).own file = .none := by
  refine ⟨?_, by simp [step, Device.kept, Own.bind, deleted]⟩
  rintro ⟨_, own | served⟩
  · simp [Own.bind, deleted] at own
  · exact unserved served

/-- Saying each file a run read is gone, its result naming it or not. -/
def asked (run : Run) (held : Deployment) (file : Nat) : Sent :=
  match held file with
  | none => if run.asked file then .gone else .nothing
  | some _ => run.sends held file

/-- A run that asks for a file's URL and returns nothing: by that rule its answer tells the file
deleted from the file there, by this one it does not. -/
theorem asked_discloses (file digest : Nat) :
    let run : Run := ⟨[.url file], []⟩
    asked run (fun _ => none) file ≠ asked run (fun _ => some digest) file ∧
      run.sends (fun _ => none) file = run.sends (fun _ => some digest) file := by
  simp [asked, Run.sends, Run.asked, Run.serves, Run.describes]

/-- The rule before: an answer serves every file a returned row names. -/
def named (run : Run) (held : Deployment) (file : Nat) : Sent :=
  match held file with
  | none => .nothing
  | some digest => if .id file ∈ run.result then .served digest else .nothing

/-- A run that reads no file and returns a row naming one is served it by the rule before, and by
this one is not. -/
theorem named_leaks (held : Deployment) (file digest : Nat) (holds : held file = some digest) :
    let run : Run := ⟨[], [.id file]⟩
    named run held file = .served digest ∧ run.sends held file = .nothing := by
  constructor
  · simp [named, holds]
  · exact pasted_sends_nothing _ held file (by simp [Run.asked])

/-- A returned row's fingerprint, over the ids its body names and, by the rule before, the digest of
each file. -/
def print (run : Run) (held : Deployment) : List (Value × Option Nat) :=
  run.result.map fun value =>
    match value with
    | .id file => (value, held file)
    | _ => (value, none)

theorem print_confirms (file guess digest : Nat) (wrong : guess ≠ digest) :
    let run : Run := ⟨[], [.id file]⟩
    print run (fun _ => some guess) ≠ print run (fun _ => some digest) := by
  simp [print, wrong]

/-- An answer's hash: its result and, `covers` set, the list of files it sends. -/
def hash (covers : Bool) (run : Run) (held : Deployment) : List Value × (Nat → Sent) :=
  (run.result, if covers then run.sends held else fun _ => .nothing)

theorem listed_whole (one two : Run) (before after : Deployment)
    (same : hash true one before = hash true two after) :
    one.result = two.result ∧ one.sends before = two.sends after := by
  simpa [hash] using same

/-- A run that returns a file's id and asks for its document: once the file goes, the hash over the
result alone stands though the answer now says it is gone. -/
theorem result_misses (file digest : Nat) :
    let run : Run := ⟨[.document file], [.id file]⟩
    hash false run (fun _ => some digest) = hash false run (fun _ => none) ∧
      run.sends (fun _ => some digest) file ≠ run.sends (fun _ => none) file := by
  simp [hash, Run.sends, Run.asked, Run.serves, Run.describes]

theorem landed_twice (d : Device) (query : Nat) (run : Run) (held : Deployment) :
    step (step d (.answer query run held)) (.answer query run held) =
      step d (.answer query run held) := by
  have queries : (step (step d (.answer query run held)) (.answer query run held)).queries =
      (step d (.answer query run held)).queries := by
    funext q
    by_cases same : q = query
    · simp [step, Device.kept, same]
    · cases h : d.queries q with
      | none => simp [step, Device.kept, same, h]
      | some other =>
        simp only [step, Device.kept, same, h, ite_false, Option.map_some, Option.some.injEq,
          Answer.mk.injEq, true_and]
        funext file
        split <;> simp_all
  have own : (step (step d (.answer query run held)) (.answer query run held)).own =
      (step d (.answer query run held)).own := by
    funext file
    simp only [step, Device.kept]
    split <;> simp_all
  have bytes : (step (step d (.answer query run held)) (.answer query run held)).bytes =
      (step d (.answer query run held)).bytes := by
    funext file
    have := congrFun own file
    have served : Device.served (step (step d (.answer query run held)) (.answer query run held)) file
        = Device.served (step d (.answer query run held)) file := by
      unfold Device.served; rw [queries]
    have unfolded : ∀ e : Device, (step e (.answer query run held)).bytes file =
        (e.bytes file ∧ ((step e (.answer query run held)).own file ≠ .none ∨
          Device.served (step e (.answer query run held)) file)) := fun e => rfl
    rw [unfolded (step d _), this, served, unfolded d]
    exact propext ⟨fun h => h.1, fun h => ⟨h, h.2⟩⟩
  cases h : step (step d (.answer query run held)) (.answer query run held)
  cases h' : step d (.answer query run held)
  simp_all

/-- What an upload keeps of the vault its file's sender is filed under, decided as it binds. -/
inductive Claim where
  | unbound
  | unproven
  | seated (audience : Nat)
  | unfiled
  deriving DecidableEq

inductive Who where
  | uploader
  | reader
  deriving DecidableEq

/-- A sender record under the handle the file's header names. `seated` says its vault's newest keyed
root seated `who` as it was filed, whichever of the vault's roots took it. -/
structure Filed where
  who : Who
  audience : Nat
  seated : Bool
  deriving DecidableEq

/-- What the deployment knows of one sealed file, its uploader and one reader. `roots` holds whom each
keyed root of a vault seats, the newest first and then those it succeeded; `since` is each vault that
seated the uploader at the bind or after it, which no code keeps. -/
structure World where
  roots : Nat → List (Who → Bool)
  filed : List Filed
  claim : Claim
  since : Nat → Bool

inductive Move where
  | seat (who : Who) (audience : Nat)
  | remove (who : Who) (audience : Nat)
  /-- A successor root's first `Key` lands, seating `names`. -/
  | succeed (audience : Nat) (names : Who → Bool)
  /-- A sender record filed under the vault's root `at` places before its newest, which takes it from
  an account that root seats. -/
  | file (who : Who) (audience : Nat) (at_ : Nat)
  | bind

def World.new : World := ⟨fun _ => [], [], .unbound, fun _ => false⟩

def World.bound (w : World) : Bool := w.claim ≠ .unbound

def World.seatsAt (w : World) (at_ : Nat) (who : Who) (a : Nat) : Bool :=
  ((w.roots a)[at_]?.getD fun _ => false) who

/-- A seat in the vault's newest keyed root. -/
def World.seats (w : World) : Who → Nat → Bool := w.seatsAt 0

def World.reseat (w : World) (a : Nat) (who : Who) (held : Bool) : World :=
  { w with
    roots := fun b =>
      if b = a then
        (fun other => if other = who then held else w.seats other a) :: (w.roots a).tail
      else w.roots b }

/-- The uploader's own records under the handle. -/
def World.records (w : World) : List Filed := w.filed.filter (·.who = .uploader)

/-- The one vault every record is filed under. -/
def vault : List Filed → Option Nat
  | [] => none
  | record :: rest =>
    if rest.all (·.audience = record.audience) then some record.audience else none

def World.claims (w : World) : Claim :=
  if w.records = [] then .unfiled
  else
    match vault w.records with
    | some a => if w.seats .uploader a then .seated a else .unproven
    | none => .unproven

def World.act (w : World) : Move → World
  | .seat who a => w.reseat a who true
  | .remove who a => w.reseat a who false
  | .succeed a names => { w with roots := fun b => if b = a then names :: w.roots a else w.roots b }
  | .file who a at_ =>
    if w.seatsAt at_ who a then { w with filed := ⟨who, a, w.seats who a⟩ :: w.filed } else w
  | .bind => if w.bound then w else { w with claim := w.claims }

def World.note (w : World) : World :=
  { w with since := fun a => w.since a || (w.bound && w.seats .uploader a) }

def World.move (w : World) (move : Move) : World := (w.act move).note

def World.after (w : World) (moves : List Move) : World := moves.foldl World.move w

/-- The vault an upload with no record at its bind is named by: the first one filed after, where that
vault's newest root seated him then. -/
def late (first : Option Filed) : Option Nat :=
  first.bind fun record => if record.seated then some record.audience else none

/-- The vault an answer may name to its members. -/
def World.names (w : World) : Option Nat :=
  match w.claim with
  | .unbound | .unproven => none
  | .seated a => some a
  | .unfiled => late w.records.getLast?

/-- What an answer says of a served file's bytes. -/
inductive Told where
  | sealed
  | under (audience : Nat)
  deriving DecidableEq

def told (names : Option Nat) (caller : Nat → Bool) : Told :=
  match names with
  | some a => if caller a then .under a else .sealed
  | none => .sealed

def World.told (w : World) : Told := ReadFiles.told w.names (w.seats .reader)

/-- A caller seated nowhere is told the same of a sealed file whatever vault its sender is filed
under, or none. -/
theorem unseated_blind (one two : Option Nat) (caller : Nat → Bool)
    (unseated : ∀ a, caller a = false) : told one caller = told two caller := by
  cases one <;> cases two <;> simp [told, unseated]

def Sound (w : World) : Prop :=
  (∀ a, w.claim = .seated a → w.since a = true) ∧
  (w.claim = .unfiled → ∀ record ∈ w.records, record.seated = true →
    w.since record.audience = true)

theorem note_sound (w : World) (sound : Sound w) : Sound w.note :=
  ⟨fun a claim => by simp [World.note, sound.1 a claim],
    fun claim record held seated => by simp [World.note, sound.2 claim record held seated]⟩

theorem move_sound (w : World) (move : Move) (sound : Sound w) : Sound (w.move move) := by
  cases move with
  | seat who a => exact note_sound _ sound
  | remove who a => exact note_sound _ sound
  | succeed a names => exact note_sound _ sound
  | file who a at_ =>
    simp only [World.move, World.act]
    split
    · refine ⟨fun b claim => by simp [World.note, sound.1 b claim],
        fun claim record held seated => ?_⟩
      have unfiled : w.claim = .unfiled := claim
      have held : record ∈ (⟨who, a, w.seats who a⟩ :: w.filed).filter (·.who = .uploader) := held
      simp only [List.mem_filter, List.mem_cons, decide_eq_true_eq] at held
      obtain ⟨same | old, own⟩ := held
      · subst same
        have own : who = .uploader := own
        subst own
        have seated : w.seats .uploader a = true := seated
        simp only [World.note, World.bound, unfiled, ne_eq, reduceCtorEq, not_false_eq_true,
          decide_true, Bool.true_and, Bool.or_eq_true]
        exact .inr seated
      · have := sound.2 unfiled record (by simp [World.records, old, own]) seated
        simp [World.note, this]
    · exact note_sound _ sound
  | bind =>
    simp only [World.move, World.act]
    split
    · exact note_sound _ sound
    · refine ⟨fun a claim => ?_, fun claim record held _ => ?_⟩
      · have claim : w.claims = .seated a := claim
        have seated : w.seats .uploader a = true := by
          unfold World.claims at claim
          split at claim
          · cases claim
          · split at claim
            · split at claim
              · cases claim; assumption
              · cases claim
            · cases claim
        simp only [World.note, World.bound, claim, ne_eq, reduceCtorEq, not_false_eq_true, decide_true,
          Bool.true_and, Bool.or_eq_true]
        exact .inr seated
      · have claim : w.claims = .unfiled := claim
        have held : record ∈ w.records := held
        have none : w.records = [] := by
          unfold World.claims at claim
          split at claim
          · assumption
          · split at claim
            · split at claim <;> cases claim
            · cases claim
        simp [none] at held

/-- An answer names a vault to its members only where its newest root seated the uploader at the bind
or after: a member removed before he uploads never has a file opened as the vault's. -/
theorem told_since (moves : List Move) (a : Nat)
    (named : (World.new.after moves).names = some a) :
    (World.new.after moves).since a = true := by
  have sound : Sound (World.new.after moves) := by
    suffices ∀ w, Sound w → Sound (w.after moves) from
      this World.new ⟨by simp [World.new], by simp [World.new]⟩
    clear named
    induction moves with
    | nil => exact fun _ sound => sound
    | cons move rest ih => exact fun w sound => ih _ (move_sound w move sound)
  unfold World.names at named
  split at named
  · cases named
  · cases named
  · rename_i claim
    cases named
    exact sound.1 a claim
  · rename_i claim
    obtain ⟨record, first, named⟩ := Option.bind_eq_some_iff.mp named
    split at named
    · rename_i seated
      cases named
      exact sound.2 claim record (List.mem_of_getLast? first) seated
    · cases named

/-- No move takes a name back: not a removal of the uploader, nor a later record of his under the
same handle. -/
theorem names_stand (w : World) (move : Move) (a : Nat) (named : w.names = some a) :
    (w.move move).names = some a := by
  cases move with
  | seat who b => exact named
  | remove who b => exact named
  | succeed b names => exact named
  | bind =>
    have bound : w.bound = true := by
      unfold World.names at named
      split at named <;> simp_all [World.bound]
    simpa [World.move, World.act, World.note, bound, World.names, World.records] using named
  | file who b at_ =>
    simp only [World.move, World.act]
    split
    · unfold World.names at named ⊢
      cases claim : w.claim <;> simp only [claim, World.note] at named ⊢
      · cases named
      · cases named
      · exact named
      · obtain ⟨record, first, seated⟩ := Option.bind_eq_some_iff.mp named
        refine Option.bind_eq_some_iff.mpr ⟨record, ?_, seated⟩
        have first : (w.filed.filter (·.who = .uploader)).getLast? = some record := first
        simp only [World.records, List.filter_cons]
        split
        · rw [List.getLast?_cons, first]; rfl
        · exact first
    · exact named

/-- A vault made offline: the upload binds first, then the push that waited for it roots the vault
and files the sender, and the file opens for its members. -/
theorem made_told :
    (World.new.after [.bind, .seat .uploader 0, .seat .reader 0, .file .uploader 0 0]).told =
      .under 0 := by decide

/-- A member's file under a sender he filed before, and one under a sender he files after. -/
theorem member_told :
    let w := World.new.after [.seat .uploader 0, .seat .reader 0]
    (w.after [.file .uploader 0 0, .bind]).told = .under 0 ∧
      (w.after [.bind, .file .uploader 0 0]).told = .under 0 := by decide

/-- A member removed after his upload bound and before he files its sender: the vault takes no record
from him, and the file stays sealed. -/
theorem removed_unnamed :
    let w := World.new.after [.seat .uploader 0, .bind, .remove .uploader 0, .file .uploader 0 0]
    w.records = [] ∧ w.names = none := by decide

/-- Looking the sender up as the answer is made, whatever the bind found, names the vault for a
member removed before he uploaded. -/
theorem filed_alone_opens :
    let w := World.new.after [.seat .uploader 0, .file .uploader 0 0, .remove .uploader 0, .bind]
    vault w.records = some 0 ∧ w.since 0 = false ∧ w.names = none := by decide

/-- Another account's record under the handle, in a vault that seats the uploader too. -/
theorem others_unnamed :
    (World.new.after [.seat .uploader 0, .seat .reader 0, .file .reader 0 0, .bind]).names =
      none := by decide

/-- A removed uploader files the handle under a vault of his own: the file stays named by the first,
whether he had filed its sender before the bind or after. A rule that asks every record to agree
seals it again for the members it opened for. -/
theorem second_unread :
    let w := World.new.after [.seat .uploader 0, .seat .reader 0]
    let again := [.remove .uploader 0, .seat .uploader 1, .file .uploader 1 0]
    ((w.after [.bind, .file .uploader 0 0]).after again).told = .under 0 ∧
      ((w.after [.file .uploader 0 0, .bind]).after again).told = .under 0 ∧
      vault ((w.after [.bind, .file .uploader 0 0]).after again).records = none := by decide

/-- The handle filed under a vault that removed him and one that seats him: a rule that takes any
vault seating him names the second for a file sealed under either. -/
theorem split_unnamed :
    let w := World.new.after [.seat .uploader 0, .file .uploader 0 0, .seat .uploader 1,
      .file .uploader 1 0, .remove .uploader 0, .bind]
    (w.records.find? fun record => w.seats .uploader record.audience).map (·.audience) = some 1 ∧
      w.names = none := by decide

/-- A successor left him out before he uploaded: the root his record is filed under seats him still,
and the vault does not. -/
theorem elder_seats :
    let w := World.new.after [.seat .uploader 0, .file .uploader 0 0,
      .succeed 0 (fun who => who = .reader), .bind]
    w.seatsAt 1 .uploader 0 = true ∧ w.since 0 = false ∧ w.names = none := by decide

/-- The same, his sender filed after the bind: the root the successor ended takes the record, so a
record filed after the bind is no proof of a seat after it. -/
theorem elder_files :
    let w := World.new.after [.seat .uploader 0, .succeed 0 (fun who => who = .reader), .bind,
      .file .uploader 0 1]
    vault w.records = some 0 ∧ w.since 0 = false ∧ w.names = none := by decide

/-- A member the successor kept, his file sealed and its sender filed under the root it ended: the
file opens, and stays open for the vault's members once he is removed. -/
theorem elder_kept :
    let w := World.new.after [.seat .uploader 0, .seat .reader 0, .succeed 0 (fun _ => true), .bind,
      .file .uploader 0 1]
    w.told = .under 0 ∧ (w.after [.remove .uploader 0]).told = .under 0 := by decide

/-- A reader a successor left out is told the file is sealed, and no more. -/
theorem elder_reader_sealed :
    (World.new.after [.seat .uploader 0, .seat .reader 0, .file .uploader 0 0, .bind,
      .succeed 0 (fun who => who = .uploader)]).told = .sealed := by decide

/-- What an answer reads of a sealed file: its upload, the uploader's first record under the handle,
and the caller's seat in the vault they name. -/
def World.reads (w : World) : Claim × Option Filed × Bool :=
  (w.claim, w.records.getLast?, (w.names.map (w.seats .reader)).getD false)

/-- A held answer, run again in each commit that changes what it read. -/
def hold {ρ : Type} [DecidableEq ρ] (reads : World → ρ) (held : World × Told) (move : Move) :
    World × Told :=
  let next := held.1.move move
  (next, if reads next = reads held.1 then held.2 else next.told)

theorem reads_told (one two : World) (same : one.reads = two.reads) : one.told = two.told := by
  simp only [World.reads, Prod.mk.injEq] at same
  obtain ⟨claim, first, seat⟩ := same
  have names : one.names = two.names := by simp [World.names, claim, first]
  rw [names] at seat
  unfold World.told
  rw [names]
  cases h : two.names <;> simp_all [told]

theorem held_current (moves : List Move) :
    let held := moves.foldl (hold World.reads) (World.new, World.new.told)
    held.1 = World.new.after moves ∧ held.2 = held.1.told := by
  suffices ∀ held : World × Told, held.2 = held.1.told →
      (moves.foldl (hold World.reads) held).1 = held.1.after moves ∧
        (moves.foldl (hold World.reads) held).2 = (moves.foldl (hold World.reads) held).1.told from
    this _ rfl
  induction moves with
  | nil => exact fun _ current => ⟨rfl, current⟩
  | cons move rest ih =>
    intro held current
    refine ih (hold World.reads held move) ?_
    simp only [hold]
    split
    · rename_i same
      rw [current, reads_told _ _ same]
    · rfl

/-- An answer that read the upload and not the uploader's records keeps the file sealed after he
files its sender. -/
theorem upload_alone_stale :
    let held := [.seat .uploader 0, .seat .reader 0, .bind, .file .uploader 0 0].foldl
      (hold World.claim) (World.new, World.new.told)
    held.2 = .sealed ∧ held.1.told = .under 0 := by decide

end Embedded.ReadFiles
