//! Timing on the two hard instances of devframework's tests: a whole keyboard (30 letters on 33
//! slots) and a 40-item knapsack whose loss is close to its size.
use solver::{Lp, MipOutcome, Rel, solve_mip};
use std::time::Instant;

fn main() {
    let mut s = 12345u64;
    let mut next = |lo: u64, hi: u64| {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        lo + s % (hi - lo + 1)
    };
    let (letters, slots) = (30, 33);
    let freq: Vec<f64> = (0..letters).map(|_| next(1, 97) as f64).collect();
    let cost: Vec<f64> = (0..slots).map(|_| next(1, 89) as f64).collect();
    let mut lp = Lp::new(
        freq.iter()
            .flat_map(|f| cost.iter().map(move |c| f * c))
            .collect(),
    );
    lp.hi = vec![1.0; letters * slots];
    lp.int = vec![true; letters * slots];
    for l in 0..letters {
        lp.row(
            (0..slots).map(|j| (l * slots + j, 1.0)).collect(),
            Rel::Eq,
            1.0,
        );
    }
    for j in 0..slots {
        lp.row(
            (0..letters).map(|l| (l * slots + j, 1.0)).collect(),
            Rel::Le,
            1.0,
        );
    }
    let t = Instant::now();
    let r = solve_mip(&lp);
    let (mut f, mut c) = (freq.clone(), cost.clone());
    f.sort_by(|a, b| b.total_cmp(a));
    c.sort_by(f64::total_cmp);
    let want: f64 = f.iter().zip(&c).map(|(a, b)| a * b).sum();
    match r {
        MipOutcome::Optimal { obj, nodes, .. } => {
            println!(
                "keyboard {letters}x{slots}: {obj} (rearrangement bound {want}), {nodes} nodes, {:?}",
                t.elapsed()
            )
        }
        o => println!("keyboard: {o:?}"),
    }

    let size: Vec<f64> = (0..40).map(|_| next(1, 1000) as f64).collect();
    let loss: Vec<f64> = size.iter().map(|&v| v + next(0, 19) as f64).collect();
    let target = (size.iter().sum::<f64>() / 2.0).floor();
    let mut lp = Lp::new(loss.clone());
    lp.hi = vec![1.0; 40];
    lp.int = vec![true; 40];
    lp.row(size.iter().copied().enumerate().collect(), Rel::Ge, target);
    let t = Instant::now();
    match solve_mip(&lp) {
        MipOutcome::Optimal { obj, nodes, .. } => {
            println!("knapsack 40: {obj}, {nodes} nodes, {:?}", t.elapsed())
        }
        o => println!("knapsack: {o:?}"),
    }
}
