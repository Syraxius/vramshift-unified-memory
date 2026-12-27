/- A scheduler sends back a generation, a request serial and a one-based
   queue index. Choice zero means defer. Only the owner of an outstanding
   request can consume its reply. The caller must advance the serial or
   generation using checked arithmetic before issuing another request. -/
namespace VRAMShift.Receipt

structure Key where
  generation : Nat
  serial : Nat
  deriving DecidableEq

def accepts (expected reply : Key) (choice count : Nat) : Bool :=
  decide (expected = reply ∧ expected.generation ≠ 0 ∧ expected.serial ≠ 0 ∧ choice ≤ count)

def select (expected reply : Key) (choice count : Nat) : Option Nat :=
  if accepts expected reply choice count && choice != 0 then some (choice - 1) else none

theorem valid_choice {expected reply : Key} {choice count index : Nat}
    (h : select expected reply choice count = some index) :
    reply = expected ∧ expected.generation ≠ 0 ∧ expected.serial ≠ 0 ∧
    choice = index + 1 ∧ index < count := by
  unfold select at h
  split at h
  · rename_i test
    simp [accepts] at test
    rcases test with ⟨⟨same, pos, serial, bound⟩, nonzero⟩
    exact ⟨same.symm, pos, serial, by simp at h; omega, by simp at h; omega⟩
  · contradiction

theorem deferred (expected reply : Key) (n : Nat) :
    select expected reply 0 n = none := by simp [select]

theorem fenced {a b : Key} (h : a ≠ b) (i n : Nat) :
    select a b i n = none := by simp [select, accepts, h]

theorem invalidated {a old : Key} (h : old.generation < a.generation ∨
    old.generation = a.generation ∧ old.serial < a.serial) (i n : Nat) :
    select a old i n = none := by
  apply fenced
  intro eq
  subst old
  simp at h

theorem complete (key : Key) (g : key.generation ≠ 0) (s : key.serial ≠ 0)
    {i n : Nat} (h : i < n) : select key key (i+1) n = some i := by
  simp [select, accepts, g, s, Nat.succ_le_of_lt h]

end VRAMShift.Receipt
