import VRAMShift.Checkpoint
open VRAMShift.Checkpoint

def main : IO Unit := do
  for p in phases do
    for s in states do
      for owner in [false, true] do
        for ack in [false, true] do
          IO.println (actions.idxOf (next p s owner ack))
