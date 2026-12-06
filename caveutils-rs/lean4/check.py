#!/usr/bin/env -S python3 -I
"""check.py ORACLE FZF HARNESS - hold the program to the definitions the theorems are about: the same questions to
the Lean oracle and to the program, every query of up to four of the letters on every line of up to three, and every
text of up to 70 bytes with one or two places to find. Exit 1 on the first difference."""
import itertools, os, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

LETTERS = "aAeéÉ' ^"
OPTIONS = ["", "-e", "+x", "-i", "+i"]

def texts(longest):
    return ["".join(t) for n in range(longest + 1) for t in itertools.product(LETTERS, repeat=n)]

def places():
    for length in range(71):
        yield "." * length
        for i, j in itertools.combinations_with_replacement(range(length), 2):
            text = ["."] * length
            text[j], text[i] = "A", "a"
            yield "".join(text)

def ask(command, lines):
    out = subprocess.run(command, input="".join(l + "\n" for l in lines).encode(), capture_output=True, check=True)
    return out.stdout.decode().split("\n")[:-1]

def main():
    oracle, fzf, harness = sys.argv[1:]
    env = {k: v for k, v in os.environ.items() if not k.startswith("FZF_")}
    lines, queries = texts(3), texts(4)
    data = "".join(l + "\n" for l in lines).encode()
    with tempfile.TemporaryDirectory(prefix="fzf-check-") as where:
        path = os.path.join(where, "lines")
        with open(path, "wb") as f:
            f.write(data)
        for option in OPTIONS:
            model = ask([oracle, "match", path, option], queries)

            def program(query):
                command = [fzf, "+s", *([option] if option else []), "-f", query]
                out = subprocess.run(command, input=data, capture_output=True, env=env)
                if out.returncode not in (0, 1):
                    sys.exit(f"{command}: {out.stderr.decode()}")
                return set(out.stdout.decode().split("\n")[:-1])

            with ThreadPoolExecutor(os.cpu_count()) as pool:
                found = list(pool.map(program, queries))
            words = 0
            for query, answer, got in zip(queries, model, found, strict=True):
                kind, bits = answer.split(" ")
                want = {line for line, bit in zip(lines, bits, strict=True) if bit == "1"}
                words += kind == "w"
                # of a 'word' the model says only that nothing outside these lines can match
                if not (got <= want if kind == "w" else got == want):
                    sys.exit(f"differ with {option!r} on {query!r}: only the program {sorted(got - want)[:5]}, only the model {sorted(want - got)[:5]}")
            print(f"match {option or '(default)'}: {len(queries)} queries on {len(lines)} lines, {words} of them with a 'word' (no line outside the model)")
    cases = list(places())
    model, got = ask([oracle, "find"], cases), ask([harness], cases)
    for case, want, have in zip(cases, model, got, strict=True):
        if want != have:
            sys.exit(f"find2 differs on {case!r}: the model {want}, the program {have}")
    print(f"find2: {len(cases)} texts of 0 to 70 bytes")

main()
