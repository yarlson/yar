#!/usr/bin/env sh
# Builds each fixture for WebAssembly and compares its result with the native one.
# Needs the Rust target wasm32-wasip1, a clang with wasm-ld, and Node.js.
set -eu

target_dir="${CARGO_TARGET_DIR:-target}"
yar_bin="$target_dir/debug/yar"
scripts/build-release-runtime.sh wasm32-wasip1
cargo build -p yar-cli
cargo build -p yar-runtime --release

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/native" "$work/root/tmp"
host_target="$(rustc -vV | sed -n 's/^host: //p')"
cp "$target_dir/release/libyar_runtime.a" "runtime-bundles/$host_target/yar-runtime.toml" "$work/native/"

# These programs open sockets, start programs, make symbolic links, or have tasks
# that must run at the same time.
unsupported=" concurrency_collection derive_http memory_tasks race stdlib_fs_copy stdlib_fs_links stdlib_fs_memory stdlib_http stdlib_http_client stdlib_http_tls stdlib_net stdlib_process_command tasks_owned "

checked=0
failed=0
for source in testdata/*/main.yar; do
  fixture="$(basename "$(dirname "$source")")"
  if ! YAR_RUNTIME_BUNDLE="$work/native" "$yar_bin" build "testdata/$fixture" -o "$work/program" >"$work/build" 2>&1; then
    # Fixtures for diagnostics and test runs have no program.
    continue
  fi
  YAR_OS=wasi YAR_ARCH=wasm YAR_RUNTIME_BUNDLE="$PWD/dist/runtime/wasm32-wasip1" \
    "$yar_bin" build "testdata/$fixture" -o "$work/program.wasm"
  expected=0
  YAR_MEMORY_CHECK=1 "$work/program" >"$work/expected" 2>&1 </dev/null || expected=$?
  actual=0
  node --no-warnings scripts/run-wasi.mjs "$work/program.wasm" "$work/root" >"$work/actual" 2>&1 </dev/null || actual=$?
  case "$unsupported" in
    *" $fixture "*)
      if [ "$actual" -eq 0 ]; then
        echo "$fixture works on WebAssembly now; remove it from the unsupported list" >&2
        failed=1
      fi
      continue
      ;;
  esac
  checked=$((checked + 1))
  if [ "$expected" -ne "$actual" ] || ! cmp -s "$work/expected" "$work/actual"; then
    echo "$fixture differs on WebAssembly (exit $actual, native $expected):" >&2
    diff "$work/expected" "$work/actual" >&2 || true
    failed=1
  fi
done

# Without file locks, a database file must fail to open instead of opening unprotected.
cat >"$work/main.yar" <<'EOF'
package main

import "std/fs"
import "std/sql"
import "std/time"

fn main() !i32 needs { fs.Write, time.Clock } {
    sql.open("/tmp/data.db")?
    return 0
}
EOF
YAR_OS=wasi YAR_ARCH=wasm YAR_RUNTIME_BUNDLE="$PWD/dist/runtime/wasm32-wasip1" \
  "$yar_bin" build "$work/main.yar" -o "$work/program.wasm"
node --no-warnings scripts/run-wasi.mjs "$work/program.wasm" "$work/root" >"$work/actual" 2>&1 </dev/null || true
if [ "$(cat "$work/actual")" != "unhandled error: IO" ]; then
  echo "a database file opened without a file lock:" >&2
  cat "$work/actual" >&2
  failed=1
fi

if [ "$checked" -eq 0 ] || [ "$failed" -ne 0 ]; then
  exit 1
fi
echo "verified $checked fixtures on WebAssembly"
