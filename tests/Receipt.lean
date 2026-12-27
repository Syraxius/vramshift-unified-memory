import VRAMShift.Receipt
open VRAMShift.Receipt

def main : IO Unit := do
  let edge := [0, 1, 2, 18446744073709551615]
  for g in edge do
    for s in edge do
      for r in edge do
        for t in edge do
          for choice in edge do
            for count in edge do
              IO.println (accepts ⟨g, s⟩ ⟨r, t⟩ choice count)
