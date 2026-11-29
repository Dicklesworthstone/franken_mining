# `tools/fa-conformance` — Live `INT-FA-001` (`FA-ACC-01`…`FA-ACC-13`) Conformance Suite

Isolated standalone Cargo workspace (`BD-213`, plan §21.3.1 & §21.3.7) verifying the
`franken_accounting` subprocess contract (`fa --json`, `fad`, `fa-verify`) without linking any
FA crate into FrankenMining's root workspace (`L-4`, `FD-FA-00`).

## Usage

```bash
cargo run --manifest-path tools/fa-conformance/Cargo.toml -- \
  --fa-bin-dir ../franken_accounting/target/debug \
  --fa-repo ../franken_accounting
```

### Options

- `--fa-bin-dir <dir>` (or `FA_BIN_DIR`): directory containing `fa`, `fad`, and `fa-verify`.
- `--fa-repo <dir>` (optional): path to the `franken_accounting` checkout to record its exact
  `git rev-parse --short HEAD` alongside the `franken-stack.lock` pin (`41363acb`).
- `--crash-seeds <K>` (default `5`): number of live `fad` `SIGKILL` crash-and-replan cycles for
  `FA-ACC-12` (set to `1000` for the full M3 crash campaign).
- `--scale-probe <N>` (default `0`): optional small-scale post timing probe (does NOT claim
  `FA-ACC-09` PASS unless `--scale-entries 100000 --scale-summaries 300 --release-verified`).
- `--scale-entries <N>` / `--scale-summaries <M>` / `--release-verified`: full `FA-ACC-09`
  release-scale latency & slope gate (`p99 <= 2000 ms`, `slope <= 0.02 ms/entry`).
- `--json`: emit deterministic JSON report to stdout.
- `--strict-all-pass`: exit non-zero unless every single `FA-ACC-01..13` verdict is `PASS`.
