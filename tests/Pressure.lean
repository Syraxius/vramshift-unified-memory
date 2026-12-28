import VRAMShift.ReadyWindow
import VRAMShift.Elastic
import VRAMShift.Recall
open VRAMShift.ReadyWindow

/-- Exercise the actual C integer units against unbounded Nat arithmetic.
    The C fixture also checks that a backward clock cannot return credit. -/
def main : IO Unit := do
  for p in [0:3] do
    let base := VRAMShift.Automatic.quantum p
    for t in [0,1,279,280,841,3003,2^64-1] do
      for age in [279,280] do
        for q in [31,32,149,150,179,180,279,280,999,1000] do
          for flags in [0:4] do
            let idle := VRAMShift.Elastic.linuxQuiet base t age q (flags.testBit 0) (flags.testBit 1)
            IO.println s!"{idle.toNat} {VRAMShift.ReturnWindow.turnMs true base t}"
  let m := 2^64 - 1
  for n in [0, 1, 2^28-1, 2^28, 2491323904, 2^32, 2^32+1, m] do
    let mut seen : VRAMShift.Recall.Coverage := ⟨0, 0⟩
    for offset in [0, n / 4, n / 4, n / 2, 0, n-1, m] do
      for len in [0, n/4, 1, m] do
        seen := VRAMShift.Recall.note seen n offset len
        let ok := VRAMShift.Recall.dense n seen.covered (8 * 2^30)
        IO.println s!"{seen.cursor} {seen.covered} {ok.toNat}"
  for prior in [0,1,750001,m-750000,m] do
    for now in [0,750000,750001,m] do
      IO.println (VRAMShift.Recall.due prior now).toNat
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
