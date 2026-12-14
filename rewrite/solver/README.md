# solver

A linear-programme and mixed-integer solver in Rust, with no dependencies. The first step in replacing Julia/JuMP + HiGHS
and, later, AMPL in his tools. MIT.

```rust
use solver::{Lp, Outcome, Rel, solve, verify};

// max 3x + 5y  with  x <= 4,  2y <= 12,  3x + 2y <= 18,  x, y >= 0
let mut lp = Lp::new(vec![3.0, 5.0]);
lp.maximize = true;
lp.row(vec![(0, 1.0)], Rel::Le, 4.0);
lp.row(vec![(1, 2.0)], Rel::Le, 12.0);
lp.row(vec![(0, 3.0), (1, 2.0)], Rel::Le, 18.0);
let Outcome::Optimal { x, obj, y } = solve(&lp) else { panic!() };
assert!((obj - 36.0).abs() < 1e-9);    // at (2, 6)
verify(&lp, &x, &y, 1e-7).unwrap();    // the answer proves itself
```

- `solve`: a two-phase simplex on a dense tableau. Each variable has a box `lo..hi` (either end may be infinite, so free
  variables work); rows are `<=`, `>=` or `==`. Returns `Optimal { x, obj, y }`, `Infeasible` or `Unbounded`.
- `verify(&lp, &x, &y, tol)`: checks an answer against the problem alone: the rows and the box hold, `y` has the right
  sign on every row, the reduced costs `c - A'y` are met by a bounded box end, and the primal and dual objectives are
  equal. A wrong solver cannot pass it, so the solver does not have to be trusted. For a linear programme the answer
  comes with this certificate.
- `solve_mip`: branch and bound on the most fractional variable marked `int`, depth first, pruned by the best whole
  answer so far. No certificate for the integer optimum (only the tests below).

## What was checked

All of this was run, on 2026-12-14:

- 13 unit tests in `src/lib.rs`: a textbook maximum, equalities with a free variable, boxes and an upper-only variable, infeasible vs
  unbounded, a redundant row, a degenerate vertex, a cycling example (Beale), 300 random degenerate programmes (each
  built around a known point, so each must be solved and certified), the refusal of wrong answers by each check of
  `verify` on its own, a knapsack against all subsets (60 seeds) and an assignment against all permutations (40 seeds).
- `tests/models.rs`: the five models of devframework's `opt` crate (assign, clean, window, layout, signup) written for
  this solver and held to brute force on 100 to 200 random instances each. Same models and kinds of instance as its
  `tests/brute.rs`.
- Against the oracles of the game engine (`gameengine/julia`), which were produced by HiGHS:
  `cargo run --release --example nav_check -- .../nav_cases.txt`: 120 min-cost-flow cases, same cost in all (largest
  difference 0), every certificate verified.
  `cargo run --release --example cull_check -- .../cull_cases.txt`: 1200 frustum programmes with a free variable, same
  value in all (largest difference 2.6e-14), every certificate verified.
- Mutation testing of `src/lib.rs`: 29 hand-made breakages (entering and leaving rules, ratio sign, slack signs, box
  handling, free-variable split, dual sign and recovery, the reduced-cost row, every check of `verify`, the pruning and
  rounding of branch and bound). 28 are caught by the tests or the two comparisons with HiGHS values (some by a hang
  stopped at a time limit, which counts as caught). One survives: the tie-break of the leaving row by lowest basis
  index in `simplex`, the half of Bland's rule that guarantees it stops. 300000 random degenerate programmes did not
  cycle without it either, so it stays in the code as the guarantee and is not shown by a test.

## What was not

- No AMPL reader yet, so no `.mod` file runs. That is the next step (the 13 models seen use sets, params, binary and
  integer variables, `sum`, `subject to`, and a few `abs`/`exp`/`if-then` in parameters, only linear in the variables).
- The Julia generators (`nav_oracle.jl`, `cull_oracle.jl`) are still Julia: this solver reproduces what they wrote down,
  it does not yet write the cases itself.
- The integer optimum has no certificate. It is checked by brute force on small instances.
- Speed: a dense tableau with Bland's rule. On devframework's hard instances (30 letters on 33 slots: 990 binaries, 63
  rows; a 40-item knapsack) measured with `cargo run --release --example hard`: 0.30 s and 0.91 s; before keeping the
  reduced-cost row up to date they took 7.1 s and 3.4 s. HiGHS is far faster on anything big. Nothing larger was tried.
- Floating point: the tolerance is `1e-9` in the pivots and `1e-7` or `1e-6` in the checks. Badly scaled programmes were
  not tried.

## Files

- `src/lib.rs`: the solver, `verify`, `solve_mip` and their unit tests.
- `tests/models.rs`: the five devframework models against brute force.
- `examples/nav_check.rs`, `examples/cull_check.rs`: the comparison with the stored HiGHS values.
- `examples/hard.rs`: the timing.
- `Cargo.toml`, `.gitignore`.
