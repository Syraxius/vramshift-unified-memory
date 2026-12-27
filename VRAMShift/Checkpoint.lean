/- Linux whole-process checkpointing. The single driver thread samples
   after each effect, with readers fenced. An error is not a receipt.
   A lost acknowledgement may leave the driver locked or parked. -/
namespace VRAMShift.Checkpoint

inductive Phase where
  | drain | offer | save | recover
  deriving DecidableEq, Repr
inductive Observation where
  | running | locked | parked | unknown | ended
  deriving DecidableEq, Repr
inductive Action where
  | hold | checkpoint | invite | release | restore | unlock | admit | finish
  deriving DecidableEq, Repr

open Phase Observation Action

def next (p : Phase) (s : Observation) (owns ack : Bool) : Action :=
  if s == ended then finish
  else if !owns then hold
  else match p, s with
  | drain, locked => if ack then checkpoint else hold
  | offer, locked => if ack then invite else hold
  | save, parked => if ack then release else hold
  | recover, parked => restore
  | recover, locked => unlock
  | recover, running => admit
  | _, _ => hold

theorem release_iff (p s o a) :
    next p s o a = release ↔ p = save ∧ s = parked ∧ o = true ∧ a = true := by
  cases p <;> cases s <;> cases o <;> cases a <;> decide

theorem open_iff (p s o a) :
    next p s o a = admit ↔ p = recover ∧ s = running ∧ o = true := by
  cases p <;> cases s <;> cases o <;> cases a <;> decide

theorem unknown_holds (p o a) : next p unknown o a = hold := by
  cases p <;> cases o <;> rfl

theorem no_effect_without_lease (p s a) :
    next p s false a = hold ∨ next p s false a = finish := by
  cases s <;> simp [next]

theorem checkpoint_iff (p s o a) :
    next p s o a = checkpoint ↔ p = drain ∧ s = locked ∧ o = true ∧ a = true := by
  cases p <;> cases s <;> cases o <;> cases a <;> decide

/-- Composition across the two driver calls. A speculative residency
    probe cannot make a transfer, even with spurious successful receipts. -/
def transfer (probe owns lockOK saveOK : Bool) (first last : Observation) : Prop :=
  next (if probe then offer else drain) first owns lockOK = checkpoint ∧
  next save last owns saveOK = release

theorem transfer_requires_both (probe owns l c first last) :
    transfer probe owns l c first last ↔
      probe = false ∧ owns = true ∧ l = true ∧ c = true ∧ first = locked ∧ last = parked := by
  cases probe <;> simp [transfer, checkpoint_iff, release_iff] <;> grind

def phases := [drain, offer, save, recover]
def states := [running, locked, parked, unknown, ended]
def actions := [hold, checkpoint, invite, release, restore, unlock, admit, finish]
def table : List Nat :=
  phases.flatMap fun p => states.flatMap fun s =>
    [false, true].flatMap fun o => [false, true].map fun a =>
      actions.idxOf (next p s o a)

end VRAMShift.Checkpoint
