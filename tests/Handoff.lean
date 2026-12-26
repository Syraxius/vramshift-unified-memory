import VRAMShift.Handoff
open VRAMShift.Handoff

/- Same enumeration as handoff_stub.c. Print the actual executable step,
   including the epoch and serial, independently of the table generator. -/
def main : IO Unit := do
  for p in phases do
    let s : State := ⟨p, 13, 7⟩
    for r in receipts do
      for i in [12,13,14] do
        for e in [6,7,8,9] do
          match step s i e r with
          | none => IO.println "-"
          | some t => IO.println s!"{actions.idxOf (action p)} {phases.idxOf t.phase} {t.serial} {t.epoch}"
