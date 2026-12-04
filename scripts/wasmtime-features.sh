#!/usr/bin/env bash
# Shows what a Wasmtime release changed about the features src/features.rs tracks, against the
# release before it, from Wasmtime's source at each release's tag:
#
# - the `-W` options of the `wasmtime` CLI, from `crates/cli-flags/src/lib.rs`, each with the Cargo
#   feature that gates it, if one does
# - the Cargo features the released CLI is built with, its default ones, from `Cargo.toml`: a flag
#   gated by a feature the CLI isn't built with isn't in the released CLI
# - the features on by default, the body of `Config::features` in `crates/wasmtime/src/config.rs`
# - the features Wasmtime knows of at all, from `Config::compiler_panicking_wasm_features`
#
# Usage: scripts/wasmtime-features.sh <release> [<earlier release>]
#   e.g. scripts/wasmtime-features.sh 52, which compares 52 with 51
#
# Each release is read at its `v<release>.0.0` tag, or its first patch release's when it has no
# `.0.0` tag, as 38 hasn't. Needs curl and diff.

set -euo pipefail

release="${1:?usage: $0 <release> [<earlier release>]}"
earlier="${2:-$((release - 1))}"
raw="https://raw.githubusercontent.com/bytecodealliance/wasmtime"

dir="$(mktemp -d)"
trap 'rm -rf -- "${dir:?}"' EXIT

# fetches a file of a release into the temporary directory, at the release's first tag that has it
fetch() {
  local version="$1" path="$2" out="$dir/$1-$(basename "$2")"
  for patch in 0 1 2; do
    if curl -sfL "$raw/v$version.0.$patch/$path" -o "$out"; then
      echo "$out"
      return
    fi
  done
  echo "no v$version.0.x tag has $path" >&2
  exit 1
}

# the `-W` options, one per line, e.g. `component-model-async`, with the Cargo feature gating each
options() {
  local lib="$1"
  awk '/pub struct WasmOptions \{/,/^    \}$/' "$lib" |
    grep -o 'pub [a-z0-9_]*: Option<' | sed 's/pub //; s/: Option<//; s/_/-/g' |
    while read -r option; do
      field="${option//-/_}"
      gate="$(grep -o "(\"[a-z-]*\", $field, wasm_" "$lib" | head -1 | cut -d'"' -f2 || true)"
      echo "$option${gate:+ [$gate]}"
    done | sort
}

# the CLI's default Cargo features, one per line
cli_defaults() {
  awk '/^default = \[/,/\]/' "$1" | grep -o '"[a-z0-9-]*"' | tr -d '"' | sort
}

# the statements of a function of `Config`, without comments or blank lines
body() {
  awk "/    fn $2\\(&self\\) -> WasmFeatures/,/^    }\$/" "$1" |
    grep -v '^\s*//' | grep -v '^\s*$' | sed 's/^ *//'
}

report() {
  local title="$1"
  shift
  echo "== $title"
  # diff exits 1 for files that differ
  local changes
  changes="$(diff -u "$@" | tail -n +3 | grep '^[-+]' || true)"
  echo "${changes:-   (unchanged)}"
  echo
}

for v in "$earlier" "$release"; do
  lib="$(fetch "$v" crates/cli-flags/src/lib.rs)"
  config="$(fetch "$v" crates/wasmtime/src/config.rs)"
  cargo="$(fetch "$v" Cargo.toml)"
  options "$lib" >"$dir/$v.options"
  cli_defaults "$cargo" >"$dir/$v.cli"
  body "$config" features >"$dir/$v.defaults"
  body "$config" compiler_panicking_wasm_features |
    awk '/features_known_to_wasmtime/,/;$/' >"$dir/$v.known"
done

echo "Wasmtime $release, against $earlier: - in $earlier only, + in $release only"
echo
report "-W options [the Cargo feature gating each]" "$dir/$earlier.options" "$dir/$release.options"
report "the released CLI's default Cargo features" "$dir/$earlier.cli" "$dir/$release.cli"
report "on by default, Config::features" "$dir/$earlier.defaults" "$dir/$release.defaults"
report "known to Wasmtime, Config::compiler_panicking_wasm_features" "$dir/$earlier.known" "$dir/$release.known"
