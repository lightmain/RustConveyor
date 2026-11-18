#!/bin/sh
# Run from the repository root. Existing alpha-1.0 files are never overwritten.
set -eu
test -d results
test -d docs/reports
test -x target/release/rust_conveyor
run() {
    name="$1"
    shift
    printf 'BEGIN %s\n' "$name"
    /usr/bin/time -l target/release/rust_conveyor "$@" --csv "results/alpha11-${name}.csv" \
        > "docs/reports/alpha-1.1-${name}-runtime.log" 2>&1
    printf 'PASS %s\n' "$name"
}
run scaling bench --suite scaling --frames 10000 --repeats 5
run edits bench --suite edits --operations 10000 --followup-frames 120 --repeats 5
run mixed bench --suite mixed --frames 100000 --repeats 5
run junction bench --suite junction --frames 10000 --repeats 5
run rollback bench --suite rollback --frames 10000 --repeats 5
run diagnostics bench --suite diagnostics --operations 10000
run rings bench --suite alpha11 --frames 10000 --repeats 5
run topology bench --suite alpha11-edits --operations 10000 --followup-frames 120 --repeats 5
python3 docs/reports/alpha11_summarize.py > docs/reports/alpha-1.1-measurement-validation.log
python3 docs/reports/alpha11_evidence.py > docs/reports/alpha-1.1-evidence-generation.log
