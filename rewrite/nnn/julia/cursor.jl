# Holds `Cursor::go` (nnn/src/cursor.rs) to the optimum: for every `go` line of the Rust oracle (`go ROWS ENTRIES AT FIRST TARGET
# JUMP -> AT FIRST`, screens of at least one row and lists of at least one entry) the cursor must land on the target kept
# in the list, and the first screen row must solve
#     min |x - f|   s.t.  x integer, x >= 0, x >= t - (rows - 1), x <= t, x <= max(entries - rows, 0)
# where f is the position the margin rule asks for (a step that comes within `min(3, rows/2)` rows of an edge scrolls by the
# step; a jump does not). With a list shorter than the screen the last bound is 0: the screen does not scroll.
# usage: julia --project=DEVFRAMEWORK/src/julia cursor.jl ORACLEFILE
using Opt, JuMP

function nearest(t, entries, rows, f)
    m = Opt.highs()
    @variable(m, x, Int)
    @constraint(m, x >= 0)
    @constraint(m, x >= t - (rows - 1))
    @constraint(m, x <= t)
    @constraint(m, x <= max(entries - rows, 0))
    @variable(m, d >= 0)
    @constraint(m, d >= x - f)
    @constraint(m, d >= f - x)
    @objective(m, Min, d)
    return round(Int, Opt.solve!(m))
end

wanted(rows, at, first, t, jump) = begin
    margin = min(3, rows ÷ 2)
    delta = t - at
    !jump && ((t < first + margin && delta < 0) || (t > first + rows - margin - 1 && delta > 0)) ? first + delta : first
end

memo = Dict{NTuple{4,Int},Int}()
total = 0; bad = 0
for line in eachline(ARGS[1])
    startswith(line, "go ") || continue
    p = split(line)
    rows, entries, at, first, target, jump = parse.(Int, p[2:7])
    (rows >= 1 && entries >= 1) || continue
    gat, gfirst = parse.(Int, p[9:10])
    t = clamp(target, 0, entries - 1)
    f = wanted(rows, at, first, t, jump == 1)
    best = get!(memo, (t, entries, rows, f)) do
        nearest(t, entries, rows, f)
    end
    ok = gat == t && gfirst >= 0 && gfirst <= t && gfirst >= t - (rows - 1) && gfirst <= max(entries - rows, 0) && abs(gfirst - f) <= best
    global total += 1
    if !ok
        global bad += 1
        bad <= 5 && println("not optimal: $line (wanted $f, optimum distance $best)")
    end
end
println("cursor: $total cases ($(length(memo)) integer programs), $(total - bad) optimal, $bad not")
exit(bad == 0 ? 0 : 1)
