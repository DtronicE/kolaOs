# Build notes

## Pipeline

```
env/bootstrap.sh  ->  ~/.cache/debian12-live-build (Debian 12, mmdebstrap)
env/verify.sh     ->  pre-build gate: host tools, OVMF, KVM, disk, chroot, syntax
env/enter.sh      ->  bind-mount repo at /build, chroot, run build.sh
build.sh          ->  lb clean -> cargo build (rust/) -> lb config -> auto/config -> lb build
                  ->  kola-os-*.iso + .sha256
```

The build root is **outside the repo and shared**: a new project reuses the same
Debian 12 toolchain by pointing `KOLA_BUILDROOT` at it (default
`~/.cache/debian12-live-build`). Host (Pop!_OS) is used only to host the chroot.
`live-build` never sees the host root filesystem.

`make build` runs `env/verify.sh` first and aborts on any failure.

## Invariants (do not break)

- `auto/clean` is called **by** `lb clean`. It must never call `lb` itself —
  `lb clean -> auto/clean -> lb clean` is an unbounded fork loop.
  `env/verify.sh` fails the gate if this reappears.
- `auto/build` is called **by** `lb build`. It must call `lb bootstrap`,
  `lb chroot`, `lb binary` — never `lb build`.
- **Both mirror families must be passed to `lb config`.** `--mirror-*` is only
  what gets recorded inside the image; `bootstrap_debootstrap` debootstraps from
  `LB_PARENT_MIRROR_*`, whose defaults (`deb.debian.org`) live-build persists in
  the generated `config/bootstrap` and re-sources on the next `lb config`.
  `auto/config` therefore also passes `--parent-mirror-bootstrap/chroot/binary`.
  Symptom of a regression: the log says `Checking component main on
  http://deb.debian.org` while `.mirror` names a faster host, and bootstrap
  takes hours. `env/verify.sh` fails the gate if the parent options are absent.
- **The Rust stage is `--locked --offline`.** `rust/Cargo.lock` must be committed
  and contain no registry sources (std only). `env/verify.sh` enforces both, and
  that no manifest uses workspace inheritance (cargo 1.63 cannot parse it).
- **Only one build may run.** `build.sh` holds `.lock` with `flock -n`; a second
  invocation exits immediately. Never start a build while another is running —
  `lb config` rewrites `config/` underneath it.

## Components that MUST be verified on the first build

1. **`config/bootloaders/grub-efi/grub.cfg`** — custom zero-timeout config.
   Assumes Debian live layout `/live/vmlinuz` and `/live/initrd.img`. If the ISO
   uses versioned filenames only, replace with the generated entries or add
   symlinks via a binary hook. Symptom: GRUB menu appears but any entry drops to
   a `grub>` prompt.
2. **Auto-toram initramfs patch** — `0300-kola-auto-toram.hook.chroot` inserts a
   memory check after `TORAM=` initialisation in live-boot's script. The hook
   fails the build if the anchor is missing (upstream layout change). Verify by
   booting QEMU with 2048 MB and checking `dmesg | grep KOLA`; `mount | grep
   /root` should show a tmpfs-backed root when toram is active.
3. **GRUB timeout** — `2` with `timeout_style=hidden`: no menu is drawn and the
   machine boots after 2 s, but **Esc opens the menu** (this is how the safe
   graphics entry is reached). If a menu is drawn without pressing a key, or
   boot stalls longer than ~2 s, another bootloader config won the copy.
   Confirm that Esc really opens the menu under OVMF.
4. **Rust tools in the image** — `ls -l /usr/local/bin/kola-*` (three files),
   `pgrep -a kola-`, `swapon --show` (zram0), a notification when running
   `notify-send test`. See the checklist at the end of `docs/RUST.md`.
5. **Added dependencies** — X has keyboard/mouse; Wi-Fi lists networks; PCManFM
   can mount a stick without a password prompt; icons render in the panel.

## Verification matrix

| RAM | Expected path | Check |
|---|---|---|
| 1024 MB | no toram | root device is `/dev/loop*` from USB, desktop reachable |
| 2048 MB | toram | root is tmpfs, USB can be unplugged, `free -m` shows ~ISO size consumed |
| 1024 MB + `nomodeset` | safe graphics | X starts on legacy GPUs |

## Known limits

- Bootstrap caching is disabled (`--cache-stages none`): debootstrap leaves a live
  `/proc` inside `chroot/`, and live-build's cache step copies it, failing on
  `/proc/1/task/1/mem`. `build.sh` also unmounts stale `chroot/{proc,sys,dev}` on
  entry and exit. Consequence: every full build re-runs `lb bootstrap` (~2–3 min
  at 1 MB/s). Package `.deb` caching is still on, so retries do not re-download.
- No system persistence: student work is saved to USB (`kola-save`, opt-in; or manually via PCManFM).
- Secure Boot must be disabled.
- Epiphany is the dominant memory consumer; there is no lighter fallback in v0.1.
