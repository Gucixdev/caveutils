//! The five models of devframework's `opt` crate (assign, clean, window, layout, signup), written
//! against this solver instead of good_lp + HiGHS and held to brute force on random instances.
//! The same models, the same kinds of instance: if these agree, the swap loses nothing.

use solver::{Lp, MipOutcome, Rel, solve_mip};

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }
    fn between(&mut self, low: u64, high: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        low + self.0 % (high - low + 1)
    }
    fn many(&mut self, n: usize, low: u64, high: u64) -> Vec<f64> {
        (0..n).map(|_| self.between(low, high) as f64).collect()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-7
}

fn optimum(lp: &Lp) -> Option<(Vec<f64>, f64)> {
    match solve_mip(lp) {
        MipOutcome::Optimal { x, obj, .. } => Some((x, obj)),
        MipOutcome::Infeasible => None,
        MipOutcome::Unbounded => panic!("unbounded"),
    }
}

fn binaries(c: Vec<f64>) -> Lp {
    let mut lp = Lp::new(c);
    lp.hi = vec![1.0; lp.c.len()];
    lp.int = vec![true; lp.c.len()];
    lp
}

fn subsets(n: usize) -> impl Iterator<Item = Vec<usize>> {
    (0..1u32 << n).map(move |bits| (0..n).filter(|i| bits >> i & 1 == 1).collect())
}

fn total(v: &[f64], set: &[usize]) -> f64 {
    set.iter().map(|&i| v[i]).sum()
}

/// Letters to slots: each letter one slot, a slot at most one letter, least total effort.
fn assign(freq: &[f64], cost: &[f64]) -> f64 {
    let slots = cost.len();
    let mut lp = binaries(
        freq.iter()
            .flat_map(|f| cost.iter().map(move |c| f * c))
            .collect(),
    );
    for l in 0..freq.len() {
        lp.row(
            (0..slots).map(|s| (l * slots + s, 1.0)).collect(),
            Rel::Eq,
            1.0,
        );
    }
    for s in 0..slots {
        lp.row(
            (0..freq.len()).map(|l| (l * slots + s, 1.0)).collect(),
            Rel::Le,
            1.0,
        );
    }
    optimum(&lp).expect("a slot for every letter").1
}

fn brute_assign(freq: &[f64], cost: &[f64], used: &mut Vec<usize>) -> f64 {
    let Some(&f) = freq.get(used.len()) else {
        return 0.0;
    };
    let mut best = f64::INFINITY;
    for s in 0..cost.len() {
        if !used.contains(&s) {
            used.push(s);
            best = best.min(f * cost[s] + brute_assign(freq, cost, used));
            used.pop();
        }
    }
    best
}

#[test]
fn assign_is_optimal() {
    let mut r = Rng::new(7);
    for _ in 0..200 {
        let letters = r.between(1, 5) as usize;
        let slots = letters + r.between(0, 2) as usize;
        let (freq, cost) = (r.many(letters, 1, 50), r.many(slots, 1, 20));
        let got = assign(&freq, &cost);
        assert!(
            close(got, brute_assign(&freq, &cost, &mut Vec::new())),
            "{freq:?} {cost:?}"
        );
    }
}

/// Which items to delete to free `target` at least expected loss; protected items are fixed at 0.
fn clean(size: &[f64], loss: &[f64], protected: &[bool], target: f64) -> Option<f64> {
    let mut lp = binaries(loss.to_vec());
    for (j, &kept) in protected.iter().enumerate() {
        if kept {
            lp.hi[j] = 0.0;
        }
    }
    lp.row(size.iter().copied().enumerate().collect(), Rel::Ge, target);
    optimum(&lp).map(|(_, obj)| obj)
}

#[test]
fn clean_is_optimal() {
    let mut r = Rng::new(7);
    for _ in 0..200 {
        let n = r.between(1, 9) as usize;
        let (size, loss) = (r.many(n, 1, 90), r.many(n, 1, 90));
        let protected: Vec<bool> = (0..n).map(|_| r.between(0, 3) == 0).collect();
        let target = r.between(1, 5 * n as u64 * 10) as f64;
        let want = subsets(n)
            .filter(|s| !s.iter().any(|&i| protected[i]) && total(&size, s) >= target)
            .map(|s| total(&loss, &s))
            .fold(None, |best: Option<f64>, l| {
                Some(best.map_or(l, |b| b.min(l)))
            });
        match (clean(&size, &loss, &protected, target), want) {
            (None, None) => {}
            (Some(got), Some(want)) => assert!(close(got, want), "{size:?} {loss:?} {target}"),
            other => panic!("{size:?} {loss:?} {protected:?} {target}: {other:?}"),
        }
    }
}

/// The smallest whole window `w` with `24 w - retries * step >= 24 * safety`.
fn window(retries: u32, step: f64, safety: f64) -> u32 {
    let mut lp = Lp::new(vec![1.0]);
    lp.hi = vec![1_000_000.0];
    lp.int = vec![true];
    lp.row(
        vec![(0, 24.0)],
        Rel::Ge,
        24.0 * safety + f64::from(retries) * step,
    );
    optimum(&lp).expect("a window exists").1.round() as u32
}

#[test]
fn window_is_optimal() {
    let mut r = Rng::new(7);
    for _ in 0..200 {
        let (retries, step, safety) = (
            r.between(0, 12) as u32,
            r.between(1, 48) as f64,
            r.between(0, 30) as f64,
        );
        let want = (0..10_000)
            .find(|&w| 24.0 * f64::from(w) - f64::from(retries) * step >= 24.0 * safety)
            .unwrap();
        assert_eq!(
            window(retries, step, safety),
            want,
            "{retries} {step} {safety}"
        );
    }
}

/// The widths sum to `cells`; the worst distance of an inner edge from its exact position is least.
fn layout(cells: u32, weights: &[f64]) -> f64 {
    let n = weights.len();
    let total: f64 = weights.iter().sum();
    let mut c = vec![0.0; n + 1];
    c[n] = 1.0; // the worst edge error is the last column
    let mut lp = Lp::new(c);
    for j in 0..n {
        lp.hi[j] = f64::from(cells);
        lp.int[j] = true;
    }
    lp.row(
        (0..n).map(|j| (j, 1.0)).collect(),
        Rel::Eq,
        f64::from(cells),
    );
    let mut before = 0.0;
    for (k, weight) in weights.iter().enumerate().take(n - 1) {
        before += weight;
        let exact = f64::from(cells) * before / total;
        let edge: Vec<(usize, f64)> = (0..=k).map(|j| (j, 1.0)).collect();
        let (mut up, mut down) = (edge.clone(), edge);
        up.push((n, -1.0));
        down.push((n, 1.0));
        lp.row(up, Rel::Le, exact);
        lp.row(down, Rel::Ge, exact);
    }
    optimum(&lp).expect("a split exists").1
}

fn splits(cells: u32, children: usize) -> Vec<Vec<u32>> {
    if children == 1 {
        return vec![vec![cells]];
    }
    (0..=cells)
        .flat_map(|k| {
            splits(cells - k, children - 1)
                .into_iter()
                .map(move |rest| [vec![k], rest].concat())
        })
        .collect()
}

fn worst_edge(cells: u32, weights: &[f64], width: &[u32]) -> f64 {
    let sum: f64 = weights.iter().sum();
    let (mut edge, mut before, mut worst) = (0.0, 0.0, 0.0f64);
    for (w, weight) in width.iter().zip(weights).take(weights.len() - 1) {
        edge += f64::from(*w);
        before += weight;
        worst = worst.max((edge - f64::from(cells) * before / sum).abs());
    }
    worst
}

#[test]
fn layout_is_optimal() {
    let mut r = Rng::new(7);
    for _ in 0..100 {
        let children = r.between(2, 4) as usize;
        let cells = r.between(1, 12) as u32;
        let weights = r.many(children, 1, 9);
        let want = splits(cells, children)
            .iter()
            .map(|w| worst_edge(cells, &weights, w))
            .fold(f64::INFINITY, f64::min);
        let got = layout(cells, &weights);
        assert!(close(got, want), "{cells} {weights:?}: {got} not {want}");
    }
}

/// Which `k` providers, most total worth, with a cap on two correlated kinds.
fn signup(kind: &[&str], worth: &[f64], k: u32, max_gateway: u32, max_regional: u32) -> f64 {
    let mut lp = binaries(worth.to_vec());
    lp.maximize = true;
    lp.row(
        (0..kind.len()).map(|j| (j, 1.0)).collect(),
        Rel::Le,
        f64::from(k),
    );
    for (capped, most) in [("gateway", max_gateway), ("regional", max_regional)] {
        let of_kind: Vec<(usize, f64)> = (0..kind.len())
            .filter(|&j| kind[j] == capped)
            .map(|j| (j, 1.0))
            .collect();
        lp.row(of_kind, Rel::Le, f64::from(most));
    }
    optimum(&lp).expect("the empty pick is allowed").1
}

#[test]
fn signup_is_optimal() {
    let mut r = Rng::new(7);
    for _ in 0..200 {
        let n = r.between(1, 10) as usize;
        let kinds = ["direct", "gateway", "regional"];
        let kind: Vec<&str> = (0..n).map(|_| kinds[r.between(0, 2) as usize]).collect();
        let worth = r.many(n, 1, 90);
        let (k, g, rg) = (
            r.between(1, 6) as u32,
            r.between(0, 3) as u32,
            r.between(0, 3) as u32,
        );
        let count = |s: &[usize], name: &str| s.iter().filter(|&&i| kind[i] == name).count() as u32;
        let want = subsets(n)
            .filter(|s| {
                s.len() as u32 <= k && count(s, "gateway") <= g && count(s, "regional") <= rg
            })
            .map(|s| total(&worth, &s))
            .fold(0.0, f64::max);
        assert!(
            close(signup(&kind, &worth, k, g, rg), want),
            "{kind:?} {worth:?} {k} {g} {rg}"
        );
    }
}
