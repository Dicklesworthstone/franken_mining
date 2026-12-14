# Captured Kibali HTML partner rows

DESIGN (bd-xzvb.1). The mappings in `registries/html_claims/` select the native gold
production and gold sold assertions in AngloGold Ashanti's Q3 2026 operating statistics.
They supply labels and locators, never amounts. No independent reader review is recorded.
This is JV-sensitive public information; no affiliation with either issuer is implied.

FACT. The source is SEC 6-K accession 0001973832-26-000173:
https://www.sec.gov/Archives/edgar/data/1973832/000197383226000173/agaq3sep2026operatingstati.htm

Two unmodified downloads on 2026-12-14 matched each other:
1,871,420 bytes, SHA-256
`170ccff562986f14aa4708a9ce44f15133e35972002a7379888d14a5dcbea92d`.
The response differs from the previously registered capture. Both pins remain;
the new snapshot uses `agaq3sep2026operatingstati-20261214.htm`.
Put those exact bytes under `corpus_of_input_docs/downloaded/partners/`.
A subsequent response with different bytes must not replace or be normalized into this pin.

The mappings cite Table5!C9 and Table8!C9, the same-row Kibali attribution at A9,
the combined metric/unit heading at A2, and C2–C5 for Quarter, ended, Sep and 2026.
Source bytes remain outside Git. From the repository root:

```bash
fmine html claims --issuer anglogold_ashanti \
  --definitions registries/html_claims/anglogold_kibali_2026q3_production.toml \
  --as-of 2026-12-14 --json

fmine html claims --issuer anglogold_ashanti \
  --definitions registries/html_claims/anglogold_kibali_2026q3_sold.toml \
  --as-of 2026-12-14 --json
```

OPEN. Native execution of these two original-file projections has not yet been completed;
the declared grid was inspected in the downloaded source. A successful source read would
still establish only an issuer assertion with exact label and byte citations.

A mixed-source comparison additionally requires Barrick's registered original PDF and its
separately agreed production/ownership/perimeter readings. When those inputs are present,
the HTML side is selected explicitly:

```bash
fmine mirror --asset kibali --period 2026Q3 --metric production --as-of 2026-12-14 \
  --left-issuer barrick --left-document Barrick_Q3_2026_MD-A.pdf \
  --right-issuer anglogold_ashanti \
  --right-document agaq3sep2026operatingstati-20261214.htm \
  --right-html-definitions registries/html_claims/anglogold_kibali_2026q3_production.toml \
  --json
```

Use `--metric sold` and the `anglogold_kibali_2026q3_sold.toml` mapping for gold sold.
The mappings intentionally contain one metric and one period each, matching the mirror's
explicit selection. Missing Barrick evidence remains a refusal; these HTML mappings do
not supply substitute PDF readers or establish physical truth, calibration, or authority.
