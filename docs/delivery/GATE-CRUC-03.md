# GATE-CRUC-03 monthly heap comparison

Verdict: PASS for the UTC-month known-answer scope at `3c49043b`, self-verified on
2026-11-28. Claim type is Known answers (plan §33.1).

- **Bead** BD-264.
- **Consumer** Bullion's `fmine_acctpack::heap::monthly_heap_report`.
- **Gate** The same pad, element and ownership basis must reach the same month-end
  cut in the physical posterior and the terminal book row. The report identifies
  the selected carried or reported close and labels the probability uncalibrated.

FACT. The synthetic `test_monthly_heap_report_narrows_after_panel_evidence` generated
reports for two consecutive periods. Before observations, the model assigned half
its mass below the carried 60 kg close and had P10–P90 of 40–80 kg. A 40 kg panel
collection after one day narrowed the range to 80–80 kg and the weight below book
to less than `1e-12`. The report displayed its book discrepancy and a nonzero
probability in scientific notation. The equality regression checked that the 40 kg
scenario contributes zero mass below a reported 40 kg close. The mismatch regression
refused ownership and pad mismatches and a book with later periods.

FACT. The pinned Veladero report replay (E275, PDF page 78, Table 13-3, SHA-256
`2a6827091a7613241234a9af39ea224bed8f422961bf4b0ef6850022045474c9`) used the observed
2013 year-end inventory as its opening anchor. All four subsequent closes were
within 1 troy oz. Reported minus carried residuals were −1, −1, 0 and 0 troy oz.

The scoped tests ran through RCH's native path on the exact product sources.
Reproduction commands on the checked macOS target follow.

```bash
cargo test --locked --target aarch64-apple-darwin -p fmine-acctpack -p fmine-plant
cargo test --locked --target aarch64-apple-darwin -p fmine-plant --lib \
  test_veladero_table_13_3_replays_from_2013_year_end_within_one_ounce -- --ignored
```

The PDF replay requires the local pinned report and `pdftotext`. Operator field
calibration, fiscal-calendar cuts and controller workflow integration remain open.
