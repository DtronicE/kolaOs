# Changelog

## Unreleased

### Added
- **Rust components** (`rust/`, std only, MSRV 1.63, 40 tests): `kola-guard`
  memory guardian, `kola-save` USB work saver, `kola-inventory` hardware report.
  Design and safety properties: `docs/RUST.md`.
- zram swap (`0500-kola-zram` hook) and VM sysctls for the diskless, low-RAM case.
- dunst + libnotify for bilingual (English/Kiswahili) desktop notifications.
- Desktop menu: *Save my work to USB*, *Computer info*.
- `make rust`, `make rust-test`, `make rust-smoke`; `test/rust-smoke.sh`.
- `env/verify.sh` gate: Cargo.lock present, std-only, cargo-1.63-compatible manifests.
- `.github/workflows/rust.yml`: tests on `debian:bookworm`.
- `/etc/skel/Documents` (`0600-kola-skel` hook).

### Changed
- `build.sh` compiles the Rust tools inside the chroot and stages them in
  `config/includes.chroot/usr/local/bin/`; `env/chroot-packages.txt` gains
  `cargo rustc gcc libc6-dev`.
- Panel RAM meter now runs `kola-guard status` (one small process instead of
  `free | awk`) and shows `!` / `!!` under memory pressure.
- GRUB: hidden 2 s window instead of timeout 0, so Esc reaches the
  "safe graphics" entry (previously unreachable; `docs/USB.md` suggested a
  Shift key that cannot work with timeout 0).

### Fixed (dependencies dropped by `--apt-recommends false`)
- Added `xserver-xorg-input-libinput`, `xserver-xorg-video-fbdev` (needed by the
  nomodeset entry), `wpasupplicant`, `wireless-regdb`, `alsa-ucm-conf`,
  `libpam-systemd`, `dbus-user-session`, `dbus-x11`, `policykit-1`,
  `adwaita-icon-theme`. Not yet confirmed by a boot; see `docs/DECISIONS.md`.
- `docs/DECISIONS.md` named a build root path (`~/.cache/kola-buildroot`) that the
  scripts do not use.
- `make lint` now syntax-checks `#!/bin/sh` hooks with `sh -n`, not `bash -n`.
