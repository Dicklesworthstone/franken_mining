# BUDGET-AMEND-018: `fmine-public`, one equality parse per draft

- **Crate:** `fmine-public`
- **Planned / ceiling now:** 24000 / 28000 (`registries/loc_budget.toml`; BUDGET-AMEND-001 names 27800)
- **Actual:** 27955 nonblank Rust lines with this change (`xtask check-all`, measured against `30331e96`).
- **New planned:** 27960
- **New ceiling:** 28000 (unchanged)
- **New scope:** `lint::EqualityTargets` (bd-073, T8). The publicness, quarter-sum, ownership, cost-rate and HTML
  arithmetic checks of `fmine lint` matched every finding against every snapshot cell through
  `equality_target`, which split the whole draft and tokenized, linked and built the context of the finding's
  statement on every call. `EqualityTargets` splits a draft once, parses each statement once, and builds a
  statement's context once per subject; `equality_target` is its one-amount form. Output is byte-identical on 32
  real Barrick drafts (`--through`, `--as-of`, `--as-of --discover`) and 80 mixed drafts. With `--issuer barrick
  --as-of`, a 1 KiB single-statement draft fell from 78 s to 3.7 s, a 4 KiB one from 858 s to 3.8 s, and a 4 KiB
  multi-sentence draft from 16.7 s to 3.2 s, about 2.9 s of each being the snapshot load. A 1 MiB multi-sentence
  draft takes 67 s, linear in the number of findings.
- **Alternatives:** a net-zero version does not fit (tightening comments and dropping the one-amount wrapper saves
  under ten lines), and the cache cannot live in `fmine-cli`, because it uses the crate's private grammar helpers.
- **Consequences:** `fmine-public` is 45 lines below its 28000 ceiling; the next change that adds to it needs the
  ceiling raised as well.
- **Gate served:** the measured `check-amend` in `GATE-LAYERS-00` reads this approval as the scoped allowance.
- **Approval:** approved by owner, 2026-11-29
- **Authorization:** asked in session whether to record approval for New planned ≥ 27955 with the ceiling
  unchanged, the owner chose "Approve (Recommended)".
