# PSX Launcher — Rust for Windows

This is the separate experimental Rust port of the Windows PSX Launcher. The
existing Python version in `../Windows/` remains the stable release.

## Goals

- one native Windows executable without Python, Tkinter or PyInstaller;
- the same INI format, now named `PSX Launcher.ini` beside the executable;
- compact borderless always-on-top interface;
- hamburger click to hide in the notification area and hold/drag to move;
- window position persistence and monitor-boundary clamping;
- one running launcher instance;
- `.exe`, `.lnk`, `.jar`, `.bat`, `.cmd` and PSX-directory launching;
- hidden launch flags, process status, context menus and **Quit apps**;
- one low-priority process inventory at most every five seconds.

## Behavior updates

- Menus use the launcher's dark background, white text and a subtle hover color.
- Menus close 250 ms after the pointer leaves both the triggering button and menu.
- App buttons are narrower; text size and height are unchanged.
- Launch clicks reuse the last background snapshot instead of waiting for a new CIM scan.
- A 12-second per-path guard prevents repeated clicks from starting duplicates.
- Cached status can lag external starts/stops by one refresh round.
- Quit still obtains fresh PIDs, deduplicates matches and verifies the original process
  handle for up to two seconds after a taskkill error before showing that error.
- Permission failures remain visible if process exit cannot be confirmed.
- Windows does not need Unix child reaping. Rust drops the handles returned by
  Command, and explicit verification handles are closed by an RAII guard.
- Shortcuts retain their working-directory lookup; that lookup may still add latency.

## Notification area

Click the hamburger to hide the launcher. Left-click the PSX icon near the
clock to restore it at the same position. If Windows puts it in the overflow
area, look under the up arrow. The launcher keeps checking app status while
hidden. The PSX icon also stays visible while the launcher is open. Its badge
is green when all active buttons are fully running, orange when any button is
partially running, and absent when no configured app is running.

## Settings

Open **Settings...** from the launcher's three-dot menu or by right-clicking
the PSX icon in the Windows notification area. The tray menu also lets you
restore the launcher when hidden or quit it.

Drag entries in the vertical list to change their order on the launcher.
The insertion line shows exactly where the entry will land.
Select an entry to edit its two paths and optional arguments, or use **Browse...**
to pick an executable or shortcut. **Save** writes the INI and updates the
launcher without restarting it. Running apps are not stopped or restarted.
**Cancel** discards all unsaved changes.

## Build

Install Rust with the MSVC toolchain and Microsoft C++ Build Tools, then run:

```powershell
cd Windows-Rust
.\build-app.ps1
```

The executable is written to:

```text
target\release\PSX Launcher.exe
```

Put the executable beside your existing INI and start it. If
`PSX Launcher.ini` is missing, the launcher copies `psx_app_launcher.ini` to
the new name without removing the original. If neither exists, it creates
a default configuration. If both exist, `PSX Launcher.ini` takes precedence.

## Test status

Version `2.0 beta 1` is a Windows-Rust beta.


## Launch arguments

For an `.exe` target, keep the executable path in `path1` or `path2` and
put its optional Windows command-line arguments in `args1` or `args2`:

```ini
path1 = D:\Games\PSX Addons\PSX SimLink v2.exe
args1 = --headless
```

Use double quotes around individual values containing spaces. Leave arguments
blank for other target types. For a `.lnk`, configure arguments in the shortcut
itself. Existing INI files are not replaced. Set arguments in Settings or add the optional keys manually.
