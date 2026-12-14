//! Linear programmes: `min c·x` (or max) subject to rows `a·x <= b`, `>= b` or `== b` and a box
//! `lo <= x <= hi` on each variable (either end may be infinite).
//!
//! `solve` is a two-phase simplex on a dense tableau with Bland's rule (it cannot cycle; it is not
//! fast). What matters is `verify`: an optimal answer carries the dual `y`, and `verify` checks
//! primal feasibility, dual feasibility and that both objectives are equal, using only the problem
//! and the answer. A wrong solver cannot pass it, so the solver does not have to be trusted.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rel {
    Le,
    Ge,
    Eq,
}

/// One row: (column, coefficient) pairs, the relation, the right-hand side.
pub type Row = (Vec<(usize, f64)>, Rel, f64);

#[derive(Clone, Debug)]
pub struct Lp {
    pub c: Vec<f64>,
    pub lo: Vec<f64>,
    pub hi: Vec<f64>,
    /// sparse rows: (column, coefficient) pairs, relation, right-hand side
    pub rows: Vec<Row>,
    pub maximize: bool,
    /// variables that must be whole numbers (used by `solve_mip` only)
    pub int: Vec<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// `y` is the dual of the problem in minimising form (for a maximum, `c` is negated first).
    Optimal {
        x: Vec<f64>,
        obj: f64,
        y: Vec<f64>,
    },
    Infeasible,
    Unbounded,
}

impl Lp {
    /// `n` variables, each `0 <= x`, minimising `c·x`.
    pub fn new(c: Vec<f64>) -> Self {
        let n = c.len();
        Lp {
            c,
            lo: vec![0.0; n],
            hi: vec![f64::INFINITY; n],
            rows: vec![],
            maximize: false,
            int: vec![false; n],
        }
    }
    pub fn row(&mut self, terms: Vec<(usize, f64)>, rel: Rel, rhs: f64) {
        self.rows.push((terms, rel, rhs));
    }
    /// The cost in minimising form.
    fn cost(&self) -> Vec<f64> {
        self.c
            .iter()
            .map(|&v| if self.maximize { -v } else { v })
            .collect()
    }
}

const EPS: f64 = 1e-9;

#[derive(Clone, Debug, PartialEq)]
pub enum MipOutcome {
    /// `nodes` is how many linear programmes were solved.
    Optimal {
        x: Vec<f64>,
        obj: f64,
        nodes: usize,
    },
    Infeasible,
    Unbounded,
}

/// Branch and bound: depth first, on the most fractional variable, pruned by the best whole answer
/// so far. Exact in the sense of the simplex under it (a tolerance of 1e-6 decides "whole").
pub fn solve_mip(lp: &Lp) -> MipOutcome {
    let sense = if lp.maximize { -1.0 } else { 1.0 };
    let mut best: Option<(Vec<f64>, f64)> = None; // x and the objective in minimising form
    let mut stack = vec![(lp.lo.clone(), lp.hi.clone())];
    let mut nodes = 0;
    let mut root = true;
    while let Some((lo, hi)) = stack.pop() {
        let mut sub = lp.clone();
        sub.lo = lo.clone();
        sub.hi = hi.clone();
        nodes += 1;
        let (x, obj) = match solve(&sub) {
            Outcome::Optimal { x, obj, .. } => (x, obj * sense),
            Outcome::Infeasible => {
                root = false;
                continue;
            }
            Outcome::Unbounded => {
                if root {
                    return MipOutcome::Unbounded;
                }
                continue;
            }
        };
        root = false;
        if best.as_ref().is_some_and(|b| obj >= b.1 - 1e-9) {
            continue; // cannot beat what is in hand
        }
        // the most fractional integer variable
        let pick = (0..x.len())
            .filter(|&j| lp.int[j])
            .map(|j| (j, (x[j] - x[j].round()).abs()))
            .filter(|&(_, f)| f > 1e-6)
            .fold(None::<(usize, f64)>, |a, c| match a {
                Some(a) if a.1 >= c.1 => Some(a),
                _ => Some(c),
            });
        match pick {
            None => {
                let rounded = x
                    .iter()
                    .enumerate()
                    .map(|(j, &v)| if lp.int[j] { v.round() } else { v })
                    .collect();
                best = Some((rounded, obj));
            }
            Some((j, _)) => {
                let f = x[j].floor();
                let (mut up_lo, mut down_hi) = (lo.clone(), hi.clone());
                up_lo[j] = f + 1.0;
                down_hi[j] = f;
                // the side the relaxation leans to is searched first (pushed last)
                if x[j] - f > 0.5 {
                    stack.push((lo.clone(), down_hi));
                    stack.push((up_lo, hi.clone()));
                } else {
                    stack.push((up_lo, hi.clone()));
                    stack.push((lo.clone(), down_hi));
                }
            }
        }
    }
    match best {
        Some((x, obj)) => MipOutcome::Optimal {
            x,
            obj: obj * sense,
            nodes,
        },
        None => MipOutcome::Infeasible,
    }
}

pub fn solve(lp: &Lp) -> Outcome {
    let n = lp.c.len();
    let cost = lp.cost();
    // Each original variable becomes one or two columns of >= 0: x = base + sign * s (+ s2 negative).
    let mut col = vec![(0usize, 0usize); n]; // (first column, second column or usize::MAX)
    let mut base = vec![0.0; n];
    let mut sign = vec![1.0; n];
    let mut ns = 0;
    let mut extra: Vec<(usize, f64)> = vec![]; // upper-bound rows: s <= width
    for j in 0..n {
        let (lo, hi) = (lp.lo[j], lp.hi[j]);
        if lo.is_finite() {
            base[j] = lo;
            col[j] = (ns, usize::MAX);
            if hi.is_finite() {
                extra.push((ns, hi - lo));
            }
            ns += 1;
        } else if hi.is_finite() {
            base[j] = hi;
            sign[j] = -1.0;
            col[j] = (ns, usize::MAX);
            ns += 1;
        } else {
            col[j] = (ns, ns + 1);
            ns += 2;
        }
    }
    // Rows in the new columns, with the constant moved to the right-hand side.
    let mut rows: Vec<(Vec<f64>, Rel, f64)> = vec![];
    for (terms, rel, rhs) in &lp.rows {
        let mut a = vec![0.0; ns];
        let mut b = *rhs;
        for &(j, v) in terms {
            b -= v * base[j];
            a[col[j].0] += v * sign[j];
            if col[j].1 != usize::MAX {
                a[col[j].1] -= v;
            }
        }
        rows.push((a, *rel, b));
    }
    let orig_rows = rows.len();
    for (s, w) in extra {
        let mut a = vec![0.0; ns];
        a[s] = 1.0;
        rows.push((a, Rel::Le, w));
    }
    let m = rows.len();
    // Slack columns, then one artificial per row.
    let slacks = rows.iter().filter(|r| r.1 != Rel::Eq).count();
    let width = ns + slacks + m;
    let mut t = vec![vec![0.0; width + 1]; m];
    let mut flip = vec![1.0; m];
    let mut k = ns;
    for (i, (a, rel, b)) in rows.iter().enumerate() {
        t[i][..ns].copy_from_slice(a);
        match rel {
            Rel::Le => {
                t[i][k] = 1.0;
                k += 1;
            }
            Rel::Ge => {
                t[i][k] = -1.0;
                k += 1;
            }
            Rel::Eq => {}
        }
        t[i][width] = *b;
        if *b < 0.0 {
            flip[i] = -1.0;
            for v in t[i].iter_mut() {
                *v = -*v;
            }
        }
        t[i][ns + slacks + i] = 1.0;
    }
    let art = ns + slacks;
    let mut basis: Vec<usize> = (0..m).map(|i| art + i).collect();
    // Phase 1: minimise the sum of the artificials.
    let mut c1 = vec![0.0; width];
    for v in c1[art..].iter_mut() {
        *v = 1.0;
    }
    if simplex(&mut t, &mut basis, &c1, width).is_none() {
        return Outcome::Unbounded; // cannot happen in phase 1; kept honest
    }
    let infeas: f64 = (0..m)
        .filter(|&i| basis[i] >= art)
        .map(|i| t[i][width])
        .sum();
    if infeas > 1e-7 {
        return Outcome::Infeasible;
    }
    // Push artificials out of the basis where a real column can take their place.
    for i in 0..m {
        if basis[i] >= art
            && let Some(j) = (0..art).find(|&j| t[i][j].abs() > 1e-7)
        {
            pivot(&mut t, &mut basis, i, j, width);
        }
    }
    // Phase 2.
    let mut c2 = vec![0.0; width];
    for j in 0..n {
        c2[col[j].0] += cost[j] * sign[j];
        if col[j].1 != usize::MAX {
            c2[col[j].1] -= cost[j];
        }
    }
    if simplex(&mut t, &mut basis, &c2, art).is_none() {
        return Outcome::Unbounded;
    }
    let mut s = vec![0.0; width];
    for i in 0..m {
        s[basis[i]] = t[i][width];
    }
    let x: Vec<f64> = (0..n)
        .map(|j| {
            let v = base[j] + sign[j] * s[col[j].0];
            if col[j].1 != usize::MAX {
                v - s[col[j].1]
            } else {
                v
            }
        })
        .collect();
    // The dual: y = -(reduced cost of the artificial of each row), put back the sign of a flipped row.
    let y: Vec<f64> = (0..orig_rows)
        .map(|i| {
            let d = 0.0 - (0..m).map(|r| c2[basis[r]] * t[r][art + i]).sum::<f64>();
            -d * flip[i]
        })
        .collect();
    let obj_min: f64 = (0..n).map(|j| cost[j] * x[j]).sum();
    let obj = if lp.maximize { -obj_min } else { obj_min };
    Outcome::Optimal { x, obj, y }
}

/// Bland's rule over the first `allowed` columns. `None` if the cost can fall without end.
fn simplex(t: &mut [Vec<f64>], basis: &mut [usize], c: &[f64], allowed: usize) -> Option<()> {
    let m = t.len();
    let width = c.len();
    // the reduced cost of every column, kept up to date by the pivots
    let mut d: Vec<f64> = (0..width)
        .map(|j| c[j] - (0..m).map(|i| c[basis[i]] * t[i][j]).sum::<f64>())
        .collect();
    loop {
        let Some(j) = (0..allowed).find(|&j| d[j] < -EPS) else {
            return Some(());
        };
        let mut leave: Option<(usize, f64)> = None;
        for i in 0..m {
            if t[i][j] > EPS {
                let ratio = t[i][width] / t[i][j];
                let better = match leave {
                    None => true,
                    Some((r, best)) => {
                        ratio < best - 1e-12 || (ratio <= best + 1e-12 && basis[i] < basis[r])
                    }
                };
                if better {
                    leave = Some((i, ratio));
                }
            }
        }
        let (i, _) = leave?;
        pivot(t, basis, i, j, width);
        let dj = d[j];
        for k in 0..width {
            d[k] -= dj * t[i][k];
        }
        d[j] = 0.0;
    }
}

fn pivot(t: &mut [Vec<f64>], basis: &mut [usize], i: usize, j: usize, width: usize) {
    let p = t[i][j];
    for v in t[i].iter_mut() {
        *v /= p;
    }
    let pr = t[i].clone();
    for (r, row) in t.iter_mut().enumerate() {
        if r != i && row[j] != 0.0 {
            let f = row[j];
            for k in 0..=width {
                row[k] -= f * pr[k];
            }
            row[j] = 0.0;
        }
    }
    basis[i] = j;
}

/// Check an answer against the problem alone. `Ok(gap)` if `x` is feasible, `y` is dual feasible and
/// the two objectives agree to `tol`; the gap is how far apart they are. `Err` says what failed.
pub fn verify(lp: &Lp, x: &[f64], y: &[f64], tol: f64) -> Result<f64, String> {
    let n = lp.c.len();
    let cost = lp.cost();
    for j in 0..n {
        if x[j] < lp.lo[j] - tol || x[j] > lp.hi[j] + tol {
            return Err(format!("x[{j}] = {} is outside its box", x[j]));
        }
    }
    // d = cost - A'y and the dual objective y·b + sum of the least d_j x_j over each box.
    let mut d = cost.clone();
    let mut dual = 0.0;
    for (i, (terms, rel, rhs)) in lp.rows.iter().enumerate() {
        let act: f64 = terms.iter().map(|&(j, v)| v * x[j]).sum();
        let ok = match rel {
            Rel::Le => act <= rhs + tol,
            Rel::Ge => act >= rhs - tol,
            Rel::Eq => (act - rhs).abs() <= tol,
        };
        if !ok {
            return Err(format!("row {i} is violated: {act} against {rhs}"));
        }
        let wrong = match rel {
            Rel::Le => y[i] > tol,
            Rel::Ge => y[i] < -tol,
            Rel::Eq => false,
        };
        if wrong {
            return Err(format!("the dual of row {i} has the wrong sign: {}", y[i]));
        }
        for &(j, v) in terms {
            d[j] -= y[i] * v;
        }
        dual += y[i] * rhs;
    }
    for j in 0..n {
        let low = if d[j] >= 0.0 {
            d[j] * lp.lo[j]
        } else {
            d[j] * lp.hi[j]
        };
        if d[j].abs() > tol && !low.is_finite() {
            return Err(format!(
                "the dual is not feasible at variable {j} (d = {})",
                d[j]
            ));
        }
        if d[j].abs() > tol {
            dual += low;
        }
    }
    let primal: f64 = (0..n).map(|j| cost[j] * x[j]).sum();
    let gap = (primal - dual).abs();
    if gap > tol * (1.0 + primal.abs()) {
        return Err(format!(
            "the objectives differ: primal {primal}, dual {dual}"
        ));
    }
    Ok(gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn optimal(lp: &Lp) -> (Vec<f64>, f64) {
        match solve(lp) {
            Outcome::Optimal { x, obj, y } => {
                verify(lp, &x, &y, 1e-7).expect("the certificate checks");
                (x, obj)
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn a_textbook_maximum() {
        // max 3x + 5y, x <= 4, 2y <= 12, 3x + 2y <= 18  ->  36 at (2, 6)
        let mut lp = Lp::new(vec![3.0, 5.0]);
        lp.maximize = true;
        lp.row(vec![(0, 1.0)], Rel::Le, 4.0);
        lp.row(vec![(1, 2.0)], Rel::Le, 12.0);
        lp.row(vec![(0, 3.0), (1, 2.0)], Rel::Le, 18.0);
        let (x, obj) = optimal(&lp);
        assert!(
            (obj - 36.0).abs() < 1e-9 && (x[0] - 2.0).abs() < 1e-9 && (x[1] - 6.0).abs() < 1e-9
        );
    }

    #[test]
    fn a_minimum_with_equalities_and_a_free_variable() {
        // min x + y + z, x + y == 3, y - z == 1, z free (so it can go negative)  ->  x=3-y, z=y-1: 2+y... y=0: x=3,z=-1 -> 2
        let mut lp = Lp::new(vec![1.0, 1.0, 1.0]);
        lp.lo[2] = f64::NEG_INFINITY;
        lp.row(vec![(0, 1.0), (1, 1.0)], Rel::Eq, 3.0);
        lp.row(vec![(1, 1.0), (2, -1.0)], Rel::Eq, 1.0);
        let (_, obj) = optimal(&lp);
        assert!((obj - 2.0).abs() < 1e-9);
    }

    #[test]
    fn a_box_is_kept_and_an_upper_only_variable_works() {
        // max x + y, -3 <= x <= 2, y <= 5 (no lower end), x + y >= -10  ->  7
        let mut lp = Lp::new(vec![1.0, 1.0]);
        lp.maximize = true;
        lp.lo = vec![-3.0, f64::NEG_INFINITY];
        lp.hi = vec![2.0, 5.0];
        lp.row(vec![(0, 1.0), (1, 1.0)], Rel::Ge, -10.0);
        let (x, obj) = optimal(&lp);
        assert!((obj - 7.0).abs() < 1e-9 && (x[0] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn infeasible_and_unbounded_are_told_apart() {
        let mut a = Lp::new(vec![1.0]);
        a.row(vec![(0, 1.0)], Rel::Le, 1.0);
        a.row(vec![(0, 1.0)], Rel::Ge, 2.0);
        assert_eq!(solve(&a), Outcome::Infeasible);
        let mut b = Lp::new(vec![-1.0]);
        b.row(vec![(0, 1.0)], Rel::Ge, 1.0);
        assert_eq!(solve(&b), Outcome::Unbounded);
    }

    #[test]
    fn a_redundant_row_and_a_degenerate_vertex_do_not_stop_it() {
        // min x + y, x + y == 2, 2x + 2y == 4 (the same row), x <= 2, y <= 2, x - y <= 0
        let mut lp = Lp::new(vec![1.0, 1.0]);
        lp.row(vec![(0, 1.0), (1, 1.0)], Rel::Eq, 2.0);
        lp.row(vec![(0, 2.0), (1, 2.0)], Rel::Eq, 4.0);
        lp.row(vec![(0, 1.0), (1, -1.0)], Rel::Le, 0.0);
        let (_, obj) = optimal(&lp);
        assert!((obj - 2.0).abs() < 1e-9);
    }

    fn rng(seed: u32) -> impl FnMut(u32) -> u32 {
        let mut st = seed.wrapping_mul(2_654_435_761).max(1);
        move |n| {
            st ^= st << 13;
            st ^= st >> 17;
            st ^= st << 5;
            st % n
        }
    }

    #[test]
    fn a_knapsack_equals_the_best_of_all_subsets() {
        for seed in 1..=60 {
            let mut r = rng(seed);
            let n = 3 + r(8) as usize;
            let value: Vec<f64> = (0..n).map(|_| 1.0 + r(30) as f64).collect();
            let weight: Vec<f64> = (0..n).map(|_| 1.0 + r(20) as f64).collect();
            let cap = 5.0 + r(60) as f64;
            let mut lp = Lp::new(value.clone());
            lp.maximize = true;
            lp.hi = vec![1.0; n];
            lp.int = vec![true; n];
            lp.row(weight.iter().cloned().enumerate().collect(), Rel::Le, cap);
            let best = (0u32..1 << n)
                .filter(|m| {
                    (0..n)
                        .filter(|&i| m >> i & 1 == 1)
                        .map(|i| weight[i])
                        .sum::<f64>()
                        <= cap
                })
                .map(|m| {
                    (0..n)
                        .filter(|&i| m >> i & 1 == 1)
                        .map(|i| value[i])
                        .sum::<f64>()
                })
                .fold(0.0, f64::max);
            match solve_mip(&lp) {
                MipOutcome::Optimal { x, obj, .. } => {
                    assert!(
                        (obj - best).abs() < 1e-6,
                        "seed {seed}: {obj} against {best}"
                    );
                    assert!(x.iter().all(|v| *v == 0.0 || *v == 1.0));
                }
                o => panic!("seed {seed}: {o:?}"),
            }
        }
    }

    #[test]
    fn an_assignment_equals_the_best_of_all_permutations() {
        for seed in 1..=40 {
            let mut r = rng(seed + 100);
            let n = 2 + r(3) as usize; // 2..4
            let cost: Vec<Vec<f64>> = (0..n)
                .map(|_| (0..n).map(|_| 1.0 + r(40) as f64).collect())
                .collect();
            let mut lp = Lp::new((0..n * n).map(|k| cost[k / n][k % n]).collect());
            lp.hi = vec![1.0; n * n];
            lp.int = vec![true; n * n];
            for i in 0..n {
                lp.row((0..n).map(|j| (i * n + j, 1.0)).collect(), Rel::Eq, 1.0);
                lp.row((0..n).map(|j| (j * n + i, 1.0)).collect(), Rel::Eq, 1.0);
            }
            let mut best = f64::INFINITY;
            let mut perm: Vec<usize> = (0..n).collect();
            fn go(k: usize, perm: &mut Vec<usize>, cost: &[Vec<f64>], best: &mut f64) {
                if k == perm.len() {
                    *best = best.min(perm.iter().enumerate().map(|(i, &j)| cost[i][j]).sum());
                    return;
                }
                for i in k..perm.len() {
                    perm.swap(k, i);
                    go(k + 1, perm, cost, best);
                    perm.swap(k, i);
                }
            }
            go(0, &mut perm, &cost, &mut best);
            match solve_mip(&lp) {
                MipOutcome::Optimal { obj, .. } => {
                    assert!((obj - best).abs() < 1e-6, "seed {seed}")
                }
                o => panic!("seed {seed}: {o:?}"),
            }
        }
    }

    #[test]
    fn no_whole_number_fits_and_an_unbounded_one_is_told() {
        let mut a = Lp::new(vec![1.0]);
        a.int = vec![true];
        a.row(vec![(0, 2.0)], Rel::Eq, 1.0); // x = 1/2
        assert_eq!(solve_mip(&a), MipOutcome::Infeasible);
        let mut b = Lp::new(vec![-1.0]);
        b.int = vec![true];
        assert_eq!(solve_mip(&b), MipOutcome::Unbounded);
    }

    // Each of these makes the two objectives agree on purpose, so only the one check under test can
    // refuse the answer.
    #[test]
    fn verify_refuses_each_kind_of_fault_on_its_own() {
        // a box end: cost 0, x = 11 on [0, 10] (and -1 below it)
        let mut a = Lp::new(vec![0.0]);
        a.hi = vec![10.0];
        assert!(verify(&a, &[11.0], &[], 1e-7).is_err());
        assert!(verify(&a, &[-1.0], &[], 1e-7).is_err());
        assert!(verify(&a, &[10.0], &[], 1e-7).is_ok());
        // a row of each kind, cost 0, y = 0
        for (rel, bad, good) in [
            (Rel::Le, 5.0, 1.0),
            (Rel::Ge, -5.0, 1.0),
            (Rel::Eq, 5.0, 1.0),
            (Rel::Eq, -5.0, 1.0),
        ] {
            let mut lp = Lp::new(vec![0.0]);
            lp.lo = vec![f64::NEG_INFINITY];
            lp.row(vec![(0, 1.0)], rel, 1.0);
            assert!(
                verify(&lp, &[bad], &[0.0], 1e-7).is_err(),
                "{rel:?} at {bad}"
            );
            assert!(
                verify(&lp, &[good], &[0.0], 1e-7).is_ok(),
                "{rel:?} at {good}"
            );
        }
        // a dual of the wrong sign whose objective still equals the primal one (rhs 0, a box of 0 to 10)
        let mut le = Lp::new(vec![1.0]);
        le.hi = vec![10.0];
        le.row(vec![(0, 1.0)], Rel::Le, 0.0);
        assert!(verify(&le, &[0.0], &[1.0], 1e-7).is_err());
        assert!(verify(&le, &[0.0], &[-1.0], 1e-7).is_ok());
        let mut ge = Lp::new(vec![1.0]);
        ge.hi = vec![10.0];
        ge.row(vec![(0, 1.0)], Rel::Ge, 0.0);
        assert!(verify(&ge, &[0.0], &[-1.0], 1e-7).is_err());
        assert!(verify(&ge, &[0.0], &[1.0], 1e-7).is_ok());
    }

    #[test]
    fn the_dual_must_bound_a_variable_with_an_open_end() {
        // min x, x free, no rows: d = 1 on a variable with no lower end, so no dual exists
        let mut lp = Lp::new(vec![1.0]);
        lp.lo = vec![f64::NEG_INFINITY];
        assert!(verify(&lp, &[0.0], &[], 1e-7).is_err());
        // the box end picked by the sign of d: min x on [2, 9] is 2, and max is 9
        let mut a = Lp::new(vec![1.0]);
        a.lo = vec![2.0];
        a.hi = vec![9.0];
        assert!(verify(&a, &[2.0], &[], 1e-7).is_ok());
        assert!(verify(&a, &[9.0], &[], 1e-7).is_err());
    }

    #[test]
    fn beales_cycling_example_ends() {
        // min -3/4 x4 + 20 x5 - 1/2 x6 + 6 x7: the textbook case where the largest-coefficient rule cycles
        let mut lp = Lp::new(vec![-0.75, 20.0, -0.5, 6.0]);
        lp.row(
            vec![(0, 0.25), (1, -8.0), (2, -1.0), (3, 9.0)],
            Rel::Le,
            0.0,
        );
        lp.row(
            vec![(0, 0.5), (1, -12.0), (2, -0.5), (3, 3.0)],
            Rel::Le,
            0.0,
        );
        lp.row(vec![(2, 1.0)], Rel::Le, 1.0);
        let (_, obj) = optimal(&lp);
        assert!((obj + 1.25).abs() < 1e-9);
    }

    #[test]
    fn random_degenerate_programmes_with_equalities_get_a_checked_optimum() {
        // feasible by construction (the rows are met by a chosen point, many with rhs 0), boxed, so the
        // solver must say Optimal and the certificate must hold
        let seeds: u32 = std::env::var("SEEDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(300);
        for seed in 1..=seeds {
            let mut r = rng(seed + 1000);
            let n = 3 + r(4) as usize;
            let m = 1 + r(4) as usize;
            let point: Vec<f64> = (0..n)
                .map(|_| if r(2) == 0 { 0.0 } else { r(4) as f64 })
                .collect();
            let mut lp = Lp::new((0..n).map(|_| r(9) as f64 - 4.0).collect());
            lp.hi = vec![6.0; n];
            lp.maximize = r(2) == 0;
            for _ in 0..m {
                let terms: Vec<(usize, f64)> = (0..n).map(|j| (j, r(5) as f64 - 2.0)).collect();
                let act: f64 = terms.iter().map(|&(j, v)| v * point[j]).sum();
                let rel = [Rel::Eq, Rel::Eq, Rel::Le, Rel::Ge][r(4) as usize];
                let rhs = match rel {
                    Rel::Eq => act,
                    Rel::Le => act + r(3) as f64,
                    Rel::Ge => act - r(3) as f64,
                };
                lp.row(terms, rel, rhs);
            }
            match solve(&lp) {
                Outcome::Optimal { x, y, .. } => {
                    verify(&lp, &x, &y, 1e-6).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
                }
                o => panic!("seed {seed}: {o:?} for a programme that has a point"),
            }
        }
    }

    #[test]
    fn verify_refuses_a_wrong_answer() {
        let mut lp = Lp::new(vec![1.0, 1.0]);
        lp.row(vec![(0, 1.0), (1, 1.0)], Rel::Ge, 2.0);
        // feasible but not optimal, with the right dual: the objectives differ
        assert!(verify(&lp, &[2.0, 1.0], &[1.0], 1e-7).is_err());
        // optimal x with a dual of the wrong sign
        assert!(verify(&lp, &[2.0, 0.0], &[-1.0], 1e-7).is_err());
        // infeasible x
        assert!(verify(&lp, &[0.5, 0.5], &[1.0], 1e-7).is_err());
        assert!(verify(&lp, &[2.0, 0.0], &[1.0], 1e-7).is_ok());
    }
}
