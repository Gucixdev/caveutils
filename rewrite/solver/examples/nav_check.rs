//! Solves the cases of `julia/nav_cases.txt` (the cheapest way across a grid as a minimum-cost
//! flow, solved there by HiGHS) with this solver and compares: the same cost, and a certificate
//! that `verify` accepts. `nav_check FILE`.

use solver::{Lp, Outcome, Rel, solve, verify};

fn main() {
    let path = std::env::args().nth(1).expect("nav_check FILE");
    let text = std::fs::read_to_string(path).expect("read the cases");
    let mut lines = text.lines();
    let sqrt2 = (2f32).sqrt() as f64; // the f32 value the engine uses
    let (mut n, mut reach, mut worst) = (0, 0, 0f64);
    while let Some(head) = lines.next() {
        let w: Vec<f64> = head
            .split(' ')
            .skip(1)
            .map(|v| v.parse().unwrap())
            .collect();
        let (gw, gh, diag) = (w[0] as usize, w[1] as usize, w[2] == 1.0);
        let (from, to, expect) = (
            (w[3] as usize, w[4] as usize),
            (w[5] as usize, w[6] as usize),
            w[7],
        );
        let cost: Vec<Vec<f64>> = (0..gh)
            .map(|_| {
                lines
                    .next()
                    .unwrap()
                    .split(' ')
                    .map(|v| v.parse().unwrap())
                    .collect()
            })
            .collect();
        let open = |x: i64, y: i64| {
            x >= 0
                && y >= 0
                && (x as usize) < gw
                && (y as usize) < gh
                && cost[y as usize][x as usize] > 0.0
        };
        let id = |x: usize, y: usize| y * gw + x;
        let mut edges: Vec<(usize, usize, f64)> = vec![];
        for y in 0..gh {
            for x in 0..gw {
                if cost[y][x] <= 0.0 {
                    continue;
                }
                let (xi, yi) = (x as i64, y as i64);
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    if open(xi + dx, yi + dy) {
                        edges.push((
                            id(x, y),
                            id((xi + dx) as usize, (yi + dy) as usize),
                            cost[(yi + dy) as usize][(xi + dx) as usize],
                        ));
                    }
                }
                if diag {
                    for (dx, dy) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
                        if open(xi + dx, yi + dy) && open(xi + dx, yi) && open(xi, yi + dy) {
                            edges.push((
                                id(x, y),
                                id((xi + dx) as usize, (yi + dy) as usize),
                                cost[(yi + dy) as usize][(xi + dx) as usize] * sqrt2,
                            ));
                        }
                    }
                }
            }
        }
        let (s, t) = (id(from.0, from.1), id(to.0, to.1));
        n += 1;
        let got = if s == t {
            0.0
        } else {
            let mut lp = Lp::new(edges.iter().map(|e| e.2).collect());
            for v in 0..gw * gh {
                let mut terms = vec![];
                for (i, e) in edges.iter().enumerate() {
                    if e.0 == v {
                        terms.push((i, 1.0));
                    }
                    if e.1 == v {
                        terms.push((i, -1.0));
                    }
                }
                lp.row(
                    terms,
                    Rel::Eq,
                    (v == s) as i32 as f64 - (v == t) as i32 as f64,
                );
            }
            match solve(&lp) {
                Outcome::Optimal { x, obj, y } => {
                    verify(&lp, &x, &y, 1e-7).unwrap_or_else(|e| panic!("case {n}: {e}"));
                    obj
                }
                Outcome::Infeasible => -1.0,
                Outcome::Unbounded => panic!("case {n}: unbounded"),
            }
        };
        if expect >= 0.0 {
            reach += 1;
        }
        let diff = (got - expect).abs();
        worst = worst.max(diff);
        assert!(diff < 1e-6, "case {n}: solver {got}, HiGHS {expect}");
    }
    println!(
        "{n} cases ({reach} reachable, {} not): same cost as HiGHS in all, the largest difference {worst:e}, every certificate verified",
        n - reach
    );
}
