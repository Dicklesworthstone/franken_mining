#!/usr/bin/env bash
# Checks the time proofs of the FY2026 forecast rules (BD-334.S2) with openssl, and ots when installed, so that
# anyone can check them without this repository's Rust toolchain.
#
# Usage: scripts/verify_rules_timestamp.sh [dir] [tsa_dir]   (defaults: forecasts/fy2026 and forecasts/tsa)
#
# The FMRUL1 digest is recomputed from dir/rules.toml ("FMRUL1" LF, the byte length in decimal, LF, the bytes) and
# must equal the contiguous digest in dir/rules.sha256, followed only by whitespace. Then each proof is checked:
# - each dir/rules*.tsr, an RFC 3161 reply over that digest: `openssl ts -verify` must accept it against one of
#   tsa_dir/*.pem. Optional dir/tsa_chain.pem supplies untrusted intermediate certificates.
#   gen_time_utc is the reply's time stamp to the second, before its stated accuracy;
# - dir/rules.ots, an OpenTimestamps proof of the FMRUL1 frame's bytes: `ots verify` must name a Bitcoin block.
#   Without ots installed it is reported unverified, not checked.
#
# Output: one JSON line per proof {file, sha256, proof_kind, verified, gen_time_utc, tsa_or_block}, then
# {"proofs": N, "verified": M}. Exits 0 only when at least one proof exists and every proof verifies.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
dir="${1:-$here/../forecasts/fy2026}"
tsa_dir="${2:-$here/../forecasts/tsa}"
proofs=0
verified=0
clean() { printf '%s' "$1" | tr '\n"\\' '   ' | cut -c1-300; }
emit() { # file proof_kind verified gen_time tsa_or_block
  proofs=$((proofs + 1))
  [ "$3" = true ] && verified=$((verified + 1))
  printf '{"file":"%s","sha256":"%s","proof_kind":"%s","verified":%s,"gen_time_utc":"%s","tsa_or_block":"%s"}\n' \
    "$(clean "$1")" "$hex" "$2" "$3" "$(clean "$4")" "$(clean "$5")"
}
finish() {
  echo "{\"proofs\":$proofs,\"verified\":$verified}"
  if [ "$proofs" -gt 0 ] && [ "$verified" -eq "$proofs" ]; then
    exit 0
  fi
  exit 1
}
if command -v sha256sum >/dev/null 2>&1; then
  sha() { sha256sum | cut -d' ' -f1; }
else
  sha() { shasum -a 256 | cut -d' ' -f1; }
fi
frame() {
  printf 'FMRUL1\n%s\n' "$(wc -c <"$dir/rules.toml" | tr -d ' ')"
  cat -- "$dir/rules.toml"
}
# "Oct 30 14:04:42 2026 GMT", a fraction of a second dropped, to 2026-10-30T14:04:42Z (GNU date, then BSD date).
utc() {
  local t
  t="$(printf '%s' "$1" | sed 's/\.[0-9]*//')"
  date -u -d "$t" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null ||
    date -u -j -f '%b %d %T %Y %Z' "$t" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null ||
    printf '%s' "$1"
}

if [ ! -f "$dir/rules.toml" ]; then
  hex=""
  echo "{\"error\":\"no rules.toml in $(clean "$dir")\"}"
  finish
fi
hex="$(frame | sha)"
if ! LC_ALL=C awk -v expected="$hex" '
  NR == 1 { sub(/[[:space:]]+$/, ""); matches = ("sha:" $0 == "sha:" expected); next }
  /[^[:space:]]/ { matches = 0 }
  END { exit !matches }
' <"$dir/rules.sha256"; then
  echo "{\"error\":\"rules.sha256 differs from rules.toml's FMRUL1 digest $hex\"}"
  finish
fi

# DESIGN. Only the selected root file is trusted. Embedded and supplied certificates can complete its chain.
ts_verify() {
  if [ -n "$untrusted" ]; then
    openssl ts -verify -digest "$hex" -in "$tsr" -CAfile "$1" -untrusted <(printf '%s\n' "$untrusted") 2>&1
  else
    openssl ts -verify -digest "$hex" -in "$tsr" -CAfile "$1" 2>&1
  fi
}

chain_sidecar="$dir/tsa_chain.pem"
for tsr in "$dir"/rules*.tsr; do
  [ -f "$tsr" ] || continue
  name="$(basename "$tsr")"
  ok=false
  by=""
  why="no *.pem in $tsa_dir"
  # The reply's own certificates, given again as untrusted intermediates. LibreSSL (macOS /usr/bin/openssl)
  # does not build the chain from the certificates inside the token, so DigiCert's reply failed there with
  # "unable to get local issuer certificate". Untrusted certificates cannot be a trust anchor: that is still one
  # of tsa_dir/*.pem.
  untrusted="$(openssl ts -reply -in "$tsr" -token_out 2>/dev/null | openssl pkcs7 -inform DER -print_certs 2>/dev/null)" ||
    untrusted=""
  stamp="$(openssl ts -reply -in "$tsr" -text 2>&1 | sed -n 's/^Time stamp: //p')"
  if [ -e "$chain_sidecar" ] || [ -L "$chain_sidecar" ]; then
    if [ -L "$chain_sidecar" ] || [ ! -f "$chain_sidecar" ] ||
      ! sidecar_pem="$(cat -- "$chain_sidecar")" || [ -z "$sidecar_pem" ]; then
      emit "$name" rfc3161 false "$(utc "$stamp")" "cannot read nonempty tsa_chain.pem"
      continue
    fi
    untrusted="$untrusted"$'\n'"$sidecar_pem"
  fi
  for chain in "$tsa_dir"/*.pem; do
    [ -f "$chain" ] || continue
    if out="$(ts_verify "$chain")"; then
      ok=true
      by="$(basename "$chain")"
      break
    fi
    why="$(basename "$chain"): $(printf '%s' "$out" | tail -1)"
  done
  if [ "$ok" = true ]; then
    emit "$name" rfc3161 true "$(utc "$stamp")" "$by"
  else
    emit "$name" rfc3161 false "$(utc "$stamp")" "$why"
  fi
done

if [ -f "$dir/rules.ots" ]; then
  if command -v ots >/dev/null 2>&1; then
    framefile="$(mktemp "${TMPDIR:-/tmp}/fmine-rules-frame.XXXXXX")"
    frame >"$framefile"
    out="$(ots verify -f "$framefile" "$dir/rules.ots" 2>&1)"
    block="$(printf '%s' "$out" | grep -o 'Bitcoin block [0-9]*' | head -1)"
    when="$(printf '%s' "$out" | sed -n 's/.*attests existence as of //p' | head -1)"
    if [ -n "$block" ]; then
      emit rules.ots opentimestamps true "$when" "$block"
    else
      emit rules.ots opentimestamps false "" "$(printf '%s' "$out" | tail -1)"
    fi
  else
    emit rules.ots opentimestamps false "" "ots is not installed: not checked"
  fi
fi

finish
