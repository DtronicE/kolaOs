# Writing the Kola OS USB stick

## 1. Verify the download

```bash
sha256sum -c kola-os-0.1-amd64.iso.sha256
```

## 2. Write it

### Windows (teachers / school lab)

1. Download **Rufus** (portable, no install): <https://rufus.ie>
2. Select the USB stick (8 GB minimum, contents will be erased).
3. Select the Kola OS ISO.
4. Partition scheme: **GPT**. Target system: **UEFI (non-CSM)**.
5. Start, accept the two warnings about ISOHybrid.

Balena Etcher works too but is ~150 MB; Rufus is preferred for offline labs.

### Linux

```bash
lsblk                                  # find the stick, e.g. /dev/sdb
sudo dd if=kola-os-0.1-amd64.iso of=/dev/sdb bs=4M status=progress oflag=sync
sync
```

`of=/dev/sdX` (the whole device) — **not** `/dev/sdX1`.

## 3. Firmware settings on the target machine

| Setting | Value |
|---|---|
| Boot mode | UEFI |
| Secure Boot | **Disabled** (the ISO is unsigned) |
| USB boot | Enabled |
| Fast Boot | Disabled (otherwise USB is skipped) |

## 4. First boot expectations

- No menu is shown: GRUB waits a hidden 2 s and boots on its own. **Press Esc in that window** to open the menu (needed for "safe graphics").
- Login prompt is skipped: LightDM autologins `kola` and starts Openbox.
- ≥1600 MB RAM → system copied to RAM, the stick can be removed after boot.
- <1600 MB RAM → system runs from the stick, keep it inserted.

## 5. Saving student work

There is **no persistence** for the system itself. Anything not on a USB stick is
lost on power-off. `kola-save` makes keeping work easy:

1. Plug the student's own USB stick and open it once in PCManFM (udisks2 mounts it).
2. Right-click the desktop → **Save my work to USB (Hifadhi kazi yangu)**.
   This creates a `Kola-Work` folder on the stick: saving is opt-in.
3. Keep files in **Documents**. From then on they are copied to the stick every
   30 seconds, and a message confirms problems (for example a full stick).
4. Before pulling the stick out, use the menu item once more, then eject it in
   PCManFM.
5. Next time: boot, plug the stick in, and the files come back into Documents.

**One student per session:** the first stick used owns the session. A different
student's stick is refused until the computer is restarted, so nobody receives
someone else's work. Files outside Documents are *not* saved.

## Troubleshooting

| Symptom | Cause |
|---|---|
| Boots to firmware menu, USB not listed | Secure Boot on, or Fast Boot on |
| `grub>` prompt | GRUB config/live path mismatch — see `docs/BUILD.md` |
| Black screen after GRUB | GPU/modesetting — reboot, press **Esc** during the first 2 s, choose "safe graphics" |
| Wi-Fi icon present, no networks | firmware missing (`wpasupplicant` is now installed explicitly) |
| No sound | muted: `alsamixer` (`alsa-ucm-conf` is now installed explicitly) |
