import VRAMShift.ReadyWindow
open VRAMShift.ReadyWindow

/-- Exercise the actual C integer units against unbounded Nat arithmetic.
    The C fixture also checks that a backward clock cannot return credit. -/
def main : IO Unit := do
  let mut debt := 0
  for span in [0,1,124,125,169,170,2800,4000,511999,512000,2^63-1] do
    let mut elapsed := span
    for requested in [1,170,4000,24000,2^64-1] do
      for quiet in [true,false] do
        let c := Charge.mk elapsed requested quiet
        let paid := payment debt c
        debt := nextDebt debt c
        IO.println s!"{paid} {debt}"
        elapsed := 0
