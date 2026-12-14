//! The frustum half of the engine's cull oracle, without Julia or HiGHS: for each "frustum" line of
//! cull_cases.txt build the six planes from the camera's own numbers, and for each "box" line that
//! follows solve `max t` (every plane's unit distance of a point in the box is >= t), check the
//! certificate with `verify`, and compare t with the value HiGHS stored.
//!
//! cargo run --release --example cull_check -- /path/to/cull_cases.txt

use solver::{Lp, Outcome, Rel, solve, verify};

type V = [f64; 3];

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> V {
    let n = dot(a, a).sqrt();
    [a[0] / n, a[1] / n, a[2] / n]
}
fn add(a: V, b: V, s: f64) -> V {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}
fn neg(a: V) -> V {
    [-a[0], -a[1], -a[2]]
}

/// The six half-spaces as (unit normal pointing in, a point on the plane), as the Julia oracle builds them.
fn planes(eye: V, target: V, fov: f64, aspect: f64, near: f64, far: f64) -> Vec<(V, V)> {
    let f = unit(add(target, eye, -1.0));
    let r = unit(cross(f, [0.0, 1.0, 0.0]));
    let u = cross(r, f);
    let tany = (fov / 2.0).tan();
    let tanx = tany * aspect;
    vec![
        (unit(f), add(eye, f, near)),
        (unit(neg(f)), add(eye, f, far)),
        (unit(add(r, f, tanx)), eye),
        (unit(add(neg(r), f, tanx)), eye),
        (unit(add(u, f, tany)), eye),
        (unit(add(neg(u), f, tany)), eye),
    ]
}

fn main() {
    let path = std::env::args().nth(1).expect("path to cull_cases.txt");
    let text = std::fs::read_to_string(path).expect("read");
    let mut cur: Vec<(V, V)> = vec![];
    let (mut n, mut worst) = (0, 0.0f64);
    for line in text.lines() {
        let w: Vec<&str> = line.split_whitespace().collect();
        let num = |i: usize| -> f64 { w[i].parse().expect("number") };
        match w[0] {
            "frustum" => {
                cur = planes(
                    [num(1), num(2), num(3)],
                    [num(4), num(5), num(6)],
                    num(7),
                    num(8),
                    num(9),
                    num(10),
                );
            }
            "box" => {
                let (lo, hi, want) = ([num(1), num(2), num(3)], [num(4), num(5), num(6)], num(7));
                let mut lp = Lp::new(vec![0.0, 0.0, 0.0, 1.0]);
                lp.maximize = true;
                lp.lo[..3].copy_from_slice(&lo);
                lp.hi[..3].copy_from_slice(&hi);
                lp.lo[3] = f64::NEG_INFINITY; // t is free
                for &(nv, x0) in &cur {
                    // n.(p - x0) >= t
                    lp.row(
                        vec![(0, nv[0]), (1, nv[1]), (2, nv[2]), (3, -1.0)],
                        Rel::Ge,
                        dot(nv, x0),
                    );
                }
                let Outcome::Optimal { x, obj, y } = solve(&lp) else {
                    panic!("no optimum for {line}");
                };
                verify(&lp, &x, &y, 1e-6).unwrap_or_else(|e| panic!("{e}: {line}"));
                worst = worst.max((obj - want).abs());
                assert!((obj - want).abs() < 1e-6, "{obj} vs {want}: {line}");
                n += 1;
            }
            _ => {}
        }
    }
    println!(
        "{n} frustum LPs: same value as HiGHS in all, largest difference {worst:e}, every certificate verified"
    );
}
