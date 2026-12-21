#!/bin/bash
# Kola OS build driver.
# MUST run as root inside the Debian 12 chroot created by env/bootstrap.sh.
set -euo pipefail
cd "$(dirname "$0")"

if [ "$(id -u)" -ne 0 ]; then
	echo "ERROR: run ./env/enter.sh (builds inside the Debian chroot)" >&2
	exit 1
fi

if ! command -v lb >/dev/null; then
	echo "ERROR: live-build missing. Run: apt-get install -y --no-install-recommends live-build" >&2
	exit 1
fi

export DEBIAN_FRONTEND=noninteractive
export LC_ALL=C

# --- single instance (AGENTS.md rule 2) -----------------------------------
# Overlapping builds regenerated config/bootstrap under a running lb and sent
# two debootstrap processes at the same chroot. Serialise instead.
exec 9>.lock
if ! flock -n 9; then
	echo "ERROR: another Kola OS build is already running (.lock held)." >&2
	echo "       Wait for it, or run 'make reset' if it is dead." >&2
	exit 1
fi
echo ">> lock acquired (.lock)"

# --- mandatory disk pre-flight (AGENTS.md rule 1) -------------------------
MIN_FREE_GB=20
AVAIL_KB=$(df -Pk / | awk 'NR==2 {print $4}')
MIN_KB=$((MIN_FREE_GB * 1024 * 1024))
if [ "${AVAIL_KB:-0}" -lt "${MIN_KB}" ]; then
	echo "ERROR: $(awk -v k="${AVAIL_KB:-0}" 'BEGIN{printf "%.1f", k/1024/1024}') GB free on /," \
		"${MIN_FREE_GB} GB required. Aborting before touching the tree." >&2
	exit 1
fi
echo ">> disk: $(awk -v k="${AVAIL_KB}" 'BEGIN{printf "%.0f", k/1024/1024}') GB free on / (min ${MIN_FREE_GB} GB)"

# debootstrap can leave /proc, /sys or /dev mounted inside chroot/. A live procfs
# there makes `cp -a chroot cache/bootstrap` (mandatory bootstrap cache) die on
# /proc/1/task/1/mem, and makes `lb clean` fail with EBUSY.
unmount_stale() {
	local d
	for d in chroot/proc chroot/sys chroot/dev/pts chroot/dev; do
		if mountpoint -q "$d" 2>/dev/null; then
			echo ">> unmounting stale $d"
			umount "$d" 2>/dev/null || umount -l "$d" 2>/dev/null || true
		fi
	done
}
unmount_stale
trap unmount_stale EXIT

apt-get update -qq
apt-get install -y --no-install-recommends live-build ca-certificates cargo rustc gcc libc6-dev

echo ">> cleaning previous state"
lb clean --purge || true
rm -rf binary cache .tmp

# --- Rust components (rust/, std only, no network) ------------------------
# Built here, inside the Debian 12 chroot, so the binaries link against the same
# glibc as the image they ship in. Staged into includes.chroot, which live-build
# copies into the root filesystem.
echo ">> building Rust components ($(cargo --version))"
(cd rust && cargo build --release --locked --offline)
RUST_BIN=config/includes.chroot/usr/local/bin
rm -rf "${RUST_BIN}"
mkdir -p "${RUST_BIN}"
for tool in kola-guard kola-save kola-inventory; do
	install -m 0755 "rust/target/release/${tool}" "${RUST_BIN}/${tool}"
	file "${RUST_BIN}/${tool}" | grep -q 'ELF 64-bit.*x86-64' || {
		echo "ERROR: ${tool} is not an x86-64 ELF binary" >&2
		exit 1
	}
done
ls -l "${RUST_BIN}"

echo ">> configuring"
lb config

echo ">> building"
LOG="build-$(date +%Y%m%d-%H%M).log"
lb build 2>&1 | tee "${LOG}"

ISO=$(ls -1 kola-os-*.iso 2>/dev/null | head -1 || true)
if [ -z "${ISO}" ]; then
	echo "ERROR: no ISO produced, see ${LOG}" >&2
	exit 1
fi

echo ">> verifying live kernel paths (used by the GRUB override)"
if command -v isoinfo >/dev/null; then
	isoinfo -f -R -i "${ISO}" | grep -E '^/live/(vmlinuz|initrd\.img)$' || {
		echo "WARNING: /live/vmlinuz or /live/initrd.img not found - check config/bootloaders/grub-efi/grub.cfg" >&2
	}
fi

sha256sum "${ISO}" > "${ISO}.sha256"
ls -lh "${ISO}"
echo ">> done"
