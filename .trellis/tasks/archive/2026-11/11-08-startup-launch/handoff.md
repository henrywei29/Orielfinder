# Handoff — 11-08-startup-launch

## Current State
- **TASK_ID:** 11-08-startup-launch
- **Updated:** 2026-11-08 (local)
- **Agent:** Claude Code
- **Status:** Done. Shipped in the replaced 1.0.3 release. The user's wording is quoted in `prd.md`.
- **Commits:**
  - `9a16b9c` — the feature, on `rename/orielfolder`.
  - `5ada09e` — merge into `release/1.0.3`.
  - `196943c` — release rebuild, package version 1.0.3.1.
  - Remote `main` = `196943c`.
- **Open item — tag `v1.0.3` still points at `b227b72`**, the first 1.0.3, which has no startup switch.
  - Force-moving the tag to `196943c` was blocked by the Claude Code safety check.
  - The GitHub Release assets were replaced anyway.
  - If the user allows it, run:
    - `git tag -f -a v1.0.3 196943c`
    - `git push --force origin refs/tags/v1.0.3`

### What changed
- **Startup task in the manifest** (`Package.appxmanifest`, uap5): `windows.startupTask`, TaskId `OrielFolderStartup`, `Enabled="false"`.
  - Dev: `Executable="OrielFolderDev.exe"`, DisplayName "OrielFolder Dev".
  - Release: `OrielFolder.exe` / "OrielFolder".
  - `$targetnametoken$` is not expanded inside extensions (checked in the built AppxManifest).
- **Dev package version 1.0.1.0 → 1.0.1.1.**
  - Windows rejects re-registering the same version with a changed manifest (0x80073CFB).
  - A higher version registered from the same layout is an in-place update, and the data is kept.
  - Backup taken first: `D:\codex\startup-launch\dev-data-backup` (settings.dat + LocalState).
- **New code:**
  - `Helpers/StartupLaunchRules` (pure): Windows state → switch on/off, whether it can be changed, and the note to show.
  - `Services/StartupLaunchService`: `StartupTask.GetAsync` / `RequestEnableAsync` / `Disable`.
  - `Views/SettingsModeView.StartupLaunch.cs` plus a card in `SettingsModeView.xaml` (General, above the tray card). The note explains states the app cannot change: DisabledByUser, policy, unavailable.
- **Start in the background:**
  - `App` records `ExtendedActivationKind.StartupTask`. `App.ConsumeStartupTaskLaunch()` returns true once.
  - `MainWindow.StartupLaunch.cs` sends only the first main window to the background: hidden to the tray if MinimizeToTray is on, otherwise minimized.
  - It runs after window placement is restored (in `Uncloak`), or via a Low-priority enqueue when RememberWindowPosition is off.
- **Localization:** 6 keys, 9 languages plus Polish.
- **Tests:** `StartupLaunchRulesTests` (6). Includes manifest checks: the startup task exe must equal AssemblyName + `.exe`, and its DisplayName must equal the VisualElements DisplayName.
- **Spec:** `.trellis/spec/project/dev-release-boundary.md` now describes how a release is made, the manifest-merge rule and the Dev registration rule.

### Verification
- Dev:
  - `build-dev.ps1` builds with 0 errors.
  - Unit tests: 1265 passed, 0 failed, 3 skipped.
- Dev UI, through UIA:
  - The switch starts Off.
  - On → log `Enable -> Enabled`; the registry (read outside the container through WMI) shows State=2.
  - Off → State=0.
  - It was left Off.
  - The settings page in Chinese shows the card correctly; earlier settings were intact after the re-register.
- Release worktree:
  - Unit tests: 1265 passed (release identity).
  - Package: `OrielFolder.Desktop` 1.0.3.1; startup task exe is `OrielFolder.exe`.
  - Signatures are Valid (F7940CE8).
  - The GitHub asset digests match:
    - EXE `2BD17218…90D7`
    - source zip `B2CBC6BD…BF51`
- **Not verified:** the actual sign-in launch, which starts the app minimized or in the tray. This needs a sign-out or reboot.

### Files outside the repo
- `D:\codex\startup-launch\`: UI scripts, the data backup, the registry-check script, logs.
- `D:\codex\release-1.0.3\`: `release-build.ps1` (now expects 1.0.3.1), logs, summaries of both builds, and `release-notes.md`.
- `D:\codex\OrielFolder\distribution-20261108-030817\`: the replaced 1.0.3 artifacts.

## Checkpoint Log
- 2026-11-08 [Claude Code] Implemented the switch, re-registered Dev 1.0.1.1 in place (backup first), and checked on/off. Tests: 1265 passed.
- 2026-11-08 [Claude Code] Rebuilt 1.0.3 (package 1.0.3.1), pushed `main` `196943c`, replaced the GitHub assets and notes. The tag move was blocked; left for the user.
