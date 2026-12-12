import Nnn
open Nnn

/-- The lines of the Rust test `oracle_cursor` in nnn/src/cursor.rs, answered by the model. -/
def main : IO Unit := do
  let out ← IO.getStdout
  for rows in [-2, 1, 2, 3, 4, 7, 10] do
    for entries in [0, 1, 2, 3, 5, 10, 11, 23] do
      for cur in [0:entries + 2] do
        for first in [0:entries + 2] do
          let s : St := { cur := cur, first := first }
          let head := s!"{rows} {entries} {cur} {first}"
          let end_ (r : St) := s!"-> {r.cur} {r.first}"
          for target in List.range (entries + 3) do
            let target : Int := target - 1
            for jump in [false, true] do
              out.putStr s!"go {head} {target} {if jump then 1 else 0} {end_ (go s target entries rows jump)}\n"
          for around in [false, true] do
            let a := if around then 1 else 0
            out.putStr s!"down {head} {a} {end_ (down s entries rows around)}\n"
            out.putStr s!"up {head} {a} {end_ (up s entries rows around)}\n"
          for (d, h) in [(false, false), (false, true), (true, false), (true, true)] do
            out.putStr s!"page {head} {if d then 1 else 0} {if h then 1 else 0} {end_ (page s d h entries rows)}\n"
