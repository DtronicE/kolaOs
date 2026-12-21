# Rust components

Three small tools in `rust/` give Kola OS behaviour no stock Debian live image
has. They exist because of three facts about the target: machines have 1–2 GB
of RAM, there is no disk, and the OS lives in RAM so everything a student does
disappears at power-off.

| Tool | Problem it solves |
|---|---|
| `kola-guard` | The browser outgrows a 1 GB machine and the system swap-thrashes into a freeze |
| `kola-save` | "No persistence" means a student loses their work if they forget to copy it to USB |
| `kola-inventory` | `docs/HARDWARE.md` asks for a manual per-school checklist that decides v0.2 scope |

## Rules for this code

- **std only, no external crates.** The ISO is built offline inside a Debian 12
  chroot. `env/verify.sh` fails the gate if `Cargo.lock` contains a registry
  source. A few libc calls (`kill`, `getuid`, `sync`) are declared directly in
  `kola-common/src/sys.rs`.
- **MSRV 1.63** (Debian 12's `cargo`). No `let … else`, no `is_some_and`, no
  `[workspace.package]` inheritance (needs cargo 1.64). The gate checks the last.
- Binaries are built by `build.sh` inside the chroot (so they link against the
  image's glibc), staged into `config/includes.chroot/usr/local/bin/`.
- Every message shown to a student is **English + Kiswahili**.

```
rust/
  kola-common/     args, /proc/meminfo + PSI, /proc/mounts, JSON writer, notify, libc shims
  kola-guard/      policy.rs (thresholds, debounce)   procs.rs (victim choice)
  kola-save/       engine.rs (safe mirror)            stick.rs (ids, ownership)
  kola-inventory/  collect.rs (/proc + /sys reader)
```

## kola-guard — memory guardian

```
kola-guard status [--long]      # panel meter:  RAM 43%   (' !' low, ' !!' critical)
kola-guard run [--dry-run] ...  # started from the Openbox autostart
```

Every 2 s it reads `MemAvailable`, swap fill and (if the kernel has it) memory
PSI. Thresholds scale with installed RAM (low ≈ 15 %, critical ≈ 7 %, clamped to
100–300 MB and 50–120 MB).

- **Low** → one bilingual notification per episode.
- **Critical** → needs *real* exhaustion: RAM very short **and** zram swap
  nearly full, or RAM short while PSI reports sustained stalls. Low RAM with free
  swap is normal on a 1 GB machine and never triggers a kill. Three consecutive
  critical samples are required, with a 10 s cooldown, so a spike kills nothing.
- **Victim choice** (`procs.rs`), cheapest loss first:
  1. a browser tab renderer (`WebKitWebProcess`): Epiphany shows "page crashed,
     reload" and carries on;
  2. any other process owned by the same user;
  3. last resort only: `geany` / `lxterminal` (may hold unsaved work).

  Never touched: Xorg, Openbox, tint2, NetworkManager, D-Bus, systemd, anything
  `kola-*`, other users' processes, processes under 30 MB. Size is anonymous RSS
  (`RssAnon`), because killing a process does not make file-backed pages scarce.
  The process name is re-checked immediately before signalling (PID-reuse guard).
- Refuses to run as root. SIGTERM first, SIGKILL after 3 s.

Test it without hurting anything:

```bash
kola-guard run --once --dry-run --simulate-avail-mb 20
```

`config/hooks/normal/0500-kola-zram.hook.chroot` enables zram swap
(`min(ram/2, 2 GB)`, zstd) — it is what makes the "swap nearly full" signal
meaningful on a diskless machine.

## kola-save — student work on a USB stick

```
kola-save sync --create     # desktop menu: "Save my work to USB"  (first time)
kola-save watch             # background: every 30 s, to sticks already set up
kola-save restore | status
```

Protects `~/Documents` (created in `/etc/skel`). It mirrors one way into a
`Kola-Work/` folder on the stick.

Safety properties, all covered by tests:

- **Opt-in.** Nothing is ever written to a stick until the student chooses
  "Save my work to USB" once. A stick without `Kola-Work/` only gets a hint.
- **Never deletes** on the stick. **Never overwrites** local work on restore.
- **Crash-safe copies:** write `name.kola-tmp`, `fsync`, rename. Pulling the stick
  mid-copy cannot leave a half-written file under the real name.
- **FAT/exFAT/NTFS-safe:** bytes only (no chmod/chown, which `std::fs::copy`
  would attempt and those filesystems reject); 2 s mtime tolerance; per-file
  errors are reported, never fatal; symlinks skipped.
- **Only real sticks:** writable mounts under `/media` or `/run/media` with a
  stick-type filesystem. The boot medium (iso9660/squashfs) and read-only mounts
  are never targets.
- **One student per session.** Each work stick carries a random id in
  `Kola-Work/.kola-id`; the first stick used owns the session. If another
  student plugs a different stick into the same running computer, it is refused
  (with a bilingual message) rather than receiving the first student's files.
- **Restore on a fresh boot** brings missing files back into RAM, capped at a
  quarter of available memory.

## kola-inventory — hardware report

```
kola-inventory [--json] [--save]
```

Reads `/proc` and `/sys` without root and reports what `docs/HARDWARE.md` asks
for: CPU (and whether it is 64-bit at all), RAM and which hardware profile it
falls in, UEFI vs BIOS and **32- vs 64-bit UEFI**, Secure Boot state, GPU, screen
resolution, Wi-Fi/Ethernet chipset, bus (PCI/USB) and driver. `--save` writes JSON
to `Kola-Inventory/` on a plugged-in stick, so a teacher can collect one file per
machine. It deliberately never records serial numbers or MAC addresses.

## Testing

```bash
make rust-test     # 40 unit tests (cargo test --locked --offline)
make rust-smoke    # builds release binaries, black-box checks them
```

CI (`.github/workflows/rust.yml`) runs both inside `debian:bookworm`, i.e. on
the same cargo the ISO build uses.

## Not yet verified on real hardware

The logic is unit-tested and the tools were exercised against a real kernel
(process termination, mount-table parsing, sysfs reads). What has **not** been
done is booting an ISO containing them. Check on the first QEMU/hardware boot:

1. `pgrep -a kola-` shows `kola-guard` and `kola-save` after login.
2. `swapon --show` lists `/dev/zram0`.
3. Open Epiphany tabs until memory is short; confirm a tab (not the browser)
   is closed and a notification appears. The process name `WebKitWebProces…`
   is taken from WebKitGTK's naming and should be confirmed with `ps`.
4. Plug a stick, open it in PCManFM (udisks2 must mount it under `/media/kola/`),
   use the menu item, and confirm `Kola-Work/` appears.
5. Have a Swahili speaker review the strings in `notify(...)` calls.
