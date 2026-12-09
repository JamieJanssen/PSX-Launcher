# PSX Launcher — Rust for macOS

This is the separate experimental native Rust port. The stable Python/Tk macOS
version in `../MacOS/` remains untouched.

## Build on Apple silicon

Install Rust and the Xcode Command Line Tools, then run:

```bash
cd MacOS-Rust
chmod +x build-app.sh
./build-app.sh
```

The app is written to `~/Applications/PSX Launcher.app`. Cargo's build
cache is kept outside the repository in
`~/Library/Caches/PSX-Launcher-Rust/target`.

For one universal Apple-silicon + Intel bundle:

```bash
./build-app.sh --universal
```

The working INI remains compatible with the Python launcher and is stored at:

```text
~/Library/Application Support/PSX Launcher/PSX Launcher.ini
```

Version `2.0.0-alpha.1` must be built and tested on macOS before it can replace
the stable Python release.

## Menu bar mode

The menu bar uses the repository's `psx.icns` with a small status badge.
Click the hamburger to hide the full bar, without switching to compact mode.
Dragging the hamburger still moves the launcher. Click the menu bar icon to
restore the full bar at its saved position.

- Green: at least one button is running and all active buttons are fully running.
- Orange: at least one button is partially running.
- No badge: no configured app is running, or the first check has not finished.
- Inactive buttons do not affect the badge.

Status collection continues in one non-overlapping background worker while
hidden, at the existing five-second minimum interval. Starting applications
still uses cached process information. The initial check starts after two seconds.

The build converts `psx.icns` to an embedded PNG using macOS's built-in
`/usr/bin/sips`; no additional image tools are required. No INI migration is
needed. Windows and the Python launchers are unchanged.

Run `cargo test` on macOS to test the badge aggregation rules.

## Launch arguments

Keep the application path in `path1` or `path2` and put arguments in
`args1` or `args2`, e.g. `args1 = --headless`. Quote individual arguments
containing spaces. Arguments are passed without invoking a shell.
Inline arguments after a `.app` path also work; an explicit `argsN` takes
precedence. Arguments only apply when starting a new process. Non-bundle
executables with arguments are launched directly rather than via Finder.

## Settings (2.0 beta 1)

Open **Settings…** from the three-dot menu or by right-clicking the menu bar
icon. Drag entries to reorder them; the blue insertion line shows the drop
position. Select an entry to edit its paths and arguments. **Save** applies
changes without restarting the launcher or any running app. The menu bar menu
also offers **Show Launcher** and **Quit**.

If the new INI does not exist, the launcher copies the existing
`psx_app_launcher.ini` to `PSX Launcher.ini` without removing the original.
