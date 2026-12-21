#!/usr/bin/env bash
# Black-box checks of the built Rust tools (run `make rust` first).
# Non-invasive: nothing outside a temp dir is written, no process is killed.
set -euo pipefail
cd "$(dirname "$0")/.."

BIN=rust/target/release
fail=0
ok()  { printf '  [ OK ]   %s\n' "$1"; }
bad() { printf '  [ FAIL ] %s\n' "$1"; fail=1; }
check() { local what="$1"; shift; if "$@" >/dev/null 2>&1; then ok "$what"; else bad "$what"; fi; }

for t in kola-guard kola-save kola-inventory; do
	[ -x "${BIN}/${t}" ] || { echo "ERROR: ${BIN}/${t} missing - run 'make rust'" >&2; exit 1; }
done

echo "== kola-guard"
check "status prints 'RAM nn%'"      bash -c "${BIN}/kola-guard status | grep -Eq '^RAM [0-9]+%'"
check "plenty of RAM -> Ok"          bash -c "${BIN}/kola-guard run --once --dry-run --simulate-avail-mb 100000 | grep -q -- '-> Ok'"
check "10 MB free -> Critical"       bash -c "${BIN}/kola-guard run --once --dry-run --simulate-avail-mb 10 | grep -q -- '-> Critical'"
check "rejects unknown option"       bash -c "! ${BIN}/kola-guard --nope"

echo "== kola-inventory"
check "text report has RAM line"     bash -c "${BIN}/kola-inventory | grep -q '^RAM:'"
if command -v python3 >/dev/null; then
	check "--json is valid JSON"     bash -c "${BIN}/kola-inventory --json | python3 -m json.tool"
fi
check "no MAC address leaked"       bash -c "! ${BIN}/kola-inventory --json | grep -Eqi '([0-9a-f]{2}:){5}[0-9a-f]{2}'"

echo "== kola-save"
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
mkdir -p "${tmp}/docs"
echo "hello" > "${tmp}/docs/a.txt"
printf '/dev/sdb1 /media/kola/SMOKE vfat rw 0 0\n/dev/sr0 /media/kola/CD iso9660 ro 0 0\n' > "${tmp}/mounts"
SAVE=("${BIN}/kola-save")
ARGS=(--mounts "${tmp}/mounts" --source "${tmp}/docs" --state "${tmp}/state")
check "detects the stick, ignores the CD"   bash -c "${SAVE[*]} status ${ARGS[*]} | grep -q 'SMOKE' && ! ${SAVE[*]} status ${ARGS[*]} | grep -q 'CD'"
check "dry-run sync --create plans 1 file"  bash -c "${SAVE[*]} sync --create --dry-run ${ARGS[*]} | grep -q '1 copied'"
check "dry-run wrote nothing"               test ! -e "${tmp}/state/owner"
check "sync without --create refuses"       bash -c "! ${SAVE[*]} sync ${ARGS[*]}"

echo
if [ "${fail}" -eq 0 ]; then echo "RUST SMOKE: PASS"; else echo "RUST SMOKE: FAIL"; exit 1; fi
