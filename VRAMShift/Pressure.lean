import Init

/- The active worker can change physical backing while keeping the
   allocation live. The lease is unchanged. All byte counts are exact.
   Driver and fencing observations are inputs to the model. -/
namespace VRAMShift.Pressure

def fenced (exclusive single quiescent complete : Bool) : Bool :=
  exclusive && single && quiescent && complete

def replace (original copied compared accessible : Bool) : Bool :=
  original && copied && compared && accessible

theorem fenced_iff (e s q c : Bool) :
    fenced e s q c = true ↔ e = true ∧ s = true ∧ q = true ∧ c = true := by
  simp [fenced, and_assoc]

theorem replace_iff (o c v a : Bool) :
    replace o c v a = true ↔ o = true ∧ c = true ∧ v = true ∧ a = true := by
  simp [replace, and_assoc]

/-- Failed installation either restores the retained original handle or
    keeps admission closed. Only the two accessible states are visible. -/
inductive Outcome where
  | original | migrated | closed
  deriving DecidableEq

def finish (mapped rollback : Bool) : Outcome :=
  if mapped then .migrated else if rollback then .original else .closed

theorem cannot_reopen_missing (mapped rollback : Bool) :
    finish mapped rollback ≠ .closed ↔ mapped = true ∨ rollback = true := by
  cases mapped <;> cases rollback <;> decide

structure Mapping (α : Type) where
  addr : Nat
  owner : Nat
  data : α
  host : Bool

def move {α : Type} (old : Mapping α) (newData : α) (install undo : Bool) :
    Option (Mapping α) :=
  match finish install undo with
  | .original => some old
  | .migrated => some { old with data := newData, host := !old.host }
  | .closed => none

theorem reopened_preserves {α : Type} (old new : Mapping α) (copy : α)
    (installed undo : Bool) (verified : installed = true → copy = old.data)
    (opened : move old copy installed undo = some new) :
    new.addr = old.addr ∧ new.owner = old.owner ∧ new.data = old.data := by
  cases installed <;> cases undo <;> simp_all [move, finish] <;> subst new <;> simp_all

/-- Private new ranges consume device capacity first. Every byte that
    cannot be placed there requires physical, accessible host backing. -/
def admit (requested dev host : Nat) : Option (Nat × Nat) :=
  let d := min requested dev
  if requested - d ≤ host then some (d, requested - d) else none

theorem admitted_iff (n d h : Nat) :
    (admit n d h).isSome = true ↔ n ≤ d + h := by
  simp only [admit]
  split <;> simp <;> omega

theorem conserved {n d h x y : Nat} (ok : admit n d h = some (x, y)) :
    x ≤ d ∧ y ≤ h ∧ x+y = n := by
  simp only [admit] at ok
  split at ok <;> simp_all <;> omega

/-- Progress for whole mappings, including the last mapping which can
    overshoot the target. Available host credit must cover that rounding.
    Premises: every block in xs is eligible, fenced, and transferable.
    Any loss to the OS/allocator must be accounted for separately. -/
def recover (target free : Nat) : List Nat → Nat
  | [] => free
  | x :: xs => if target ≤ free then free else recover target (free+x) xs

theorem progress (target free : Nat) (xs : List Nat) :
    target ≤ recover target free xs ↔ target ≤ free + xs.sum := by
  induction xs generalizing free with
  | nil => simp [recover]
  | cons x xs ih =>
    simp only [recover, List.sum_cons]
    split
    · omega
    · rw [ih]; omega

theorem bounded (target free width : Nat) (xs : List Nat)
    (sizes : ∀ x ∈ xs, x ≤ width) :
    free ≤ recover target free xs ∧
    recover target free xs ≤ max free (target + width) := by
  induction xs generalizing free with
  | nil => simp [recover]; omega
  | cons x xs ih =>
    have small := sizes x (by simp)
    have tail := ih (free+x) (fun a h => sizes a (by simp [h]))
    simp only [recover]
    split <;> omega

theorem observed_progress (target free measured loss : Nat) (xs : List Nat)
    (eligible : target + loss ≤ free + xs.sum)
    (observed : recover (target + loss) free xs ≤ measured + loss) :
    target ≤ measured := by
  have := (progress (target + loss) free xs).2 eligible
  omega

end VRAMShift.Pressure
