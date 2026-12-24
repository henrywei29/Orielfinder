# Launch at startup toggle

## Goal

The user's request (2026-11-08):

> 增加一个开机启动开关，做完直接放进trellis然后替换GitHub中1.0.3的程序

That is: add a "launch at startup" switch; when done, record it in Trellis directly, then replace the 1.0.3 program on GitHub.

This message explicitly authorizes release work for this change: rebuild 1.0.3 and replace the GitHub assets.

## Requirements

- **R1:** Settings > General has a "开机启动" (launch at startup) switch, localized in every language.
- **R2:** It uses the MSIX startup task (`windows.startupTask`), which is off by default.
  - It appears in Task Manager > Startup apps.
  - No registry Run key is written.
- **R3:** The switch shows the state Windows reports. It is disabled, with an explanation, when:
  - the user turned it off in Task Manager (only the user can turn it back on there);
  - a policy controls it;
  - the startup task is not available.
- **R4:** When Windows starts the app at sign-in, the first main window opens in the background:
  - in the tray, if "close to tray" is on;
  - otherwise minimized.
- **R5:** It ships in the replaced 1.0.3 release (package version 1.0.3.1).

## Acceptance Criteria

- [x] R1–R3: checked in Dev. Turning the switch on and off shows Windows-side State 2 (on) and 0 (off).
- [ ] R4: not checked. The real trigger is signing in to Windows, which was not done.
- [x] R5: see `handoff.md`.
