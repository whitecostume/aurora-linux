# User Guide

[简体中文](usage.zh-CN.md)

This guide covers day-to-day usage of the Aurora desktop. For installation and rollback, see the [Installation guide](install.md); for building from source, see the [Developer guide](developing.md).

## Screenshots and Screen Recording

Aurora includes a native screenshot and screen-recording overlay toolbar that works across single-display and mixed-scale multi-monitor layouts.

### Open the toolbar

- Press `PrintScreen` or `Super + Shift + S` to open the bottom-centered frosted glass toolbar on the display currently under the pointer.
- Press `PrintScreen`, `Super + Shift + S`, or `Esc` (or click `×`) to dismiss the toolbar.

### Choose mode and target

From left to right, the toolbar offers:

1. **Mode**: switch between **Screenshot** and **Record** (`R`).
2. **Target**:
   - **Region** (`1`, default): capture any rectangle. Drag outside the selection to draw a new box, drag inside to move it, or drag the four corner handles to resize. A live pixel badge shows the current dimensions.
   - **Window** (`2`): hover over any visible window on the active workspace to snap to its exact frame with a window label pill; click or press `Enter` to capture it cleanly.
   - **Fullscreen** (`3`): capture or record the entire current output.
3. **Delay** (`D`): cycle between `Off`, `3s`, and `5s`. When a delay is set, a centered countdown appears before capture; press `Esc` to cancel at any time.
4. **Cursor** (`C`): include or exclude the pointer cursor (enabled by default).
5. **Primary action** (`Enter` / `Space`): **Capture** for screenshots, or **Start Recording** for video.

### After taking a screenshot

The overlay dismisses itself before pixels are captured so the mask and toolbar never appear in the image, then Aurora automatically:

- **Copies to clipboard**: places the `image/png` image on the Wayland clipboard so you can paste immediately with `Ctrl + V`.
- **Saves to disk**: writes `$XDG_PICTURES_DIR/Screenshots/Aurora-YYYYMMDD-HHMMSS.png` (defaults to `~/Pictures/Screenshots/`).
- **Plays shutter sound & shows a toast**: plays the system shutter cue and displays a toast with a thumbnail preview plus **Open** and **Show in Folder** buttons.

### Recording and stopping

- Clicking **Start Recording** starts capture immediately and shows a red live timer pill (`● MM:SS ■`) in the top ribbon.
- **One-click stop**: click the red timer pill in the top ribbon, or press `PrintScreen` / `Super + Shift + S` again, to stop and cleanly finalize the video container.
- **Output format & path**: recordings save to `$XDG_PICTURES_DIR/Screenshots/Aurora-YYYYMMDD-HHMMSS.mp4` (H.264 / `yuv420p` with fast-start metadata) and finish with an **Open** / **Show in Folder** toast.

### Capture shortcuts

| Shortcut | Action |
| --- | --- |
| `PrintScreen` / `Super + Shift + S` | Open/close the capture toolbar, or stop an active recording |
| `1` / `2` / `3` | Switch between Region, Window, and Fullscreen targets |
| `R` | Toggle Screenshot vs. Record mode |
| `D` | Cycle delay (`Off` / `3s` / `5s`) |
| `C` | Toggle pointer cursor inclusion |
| `Enter` / `Space` | Capture screenshot or start recording |
| `Esc` | Cancel countdown or close toolbar |

### Command-line recording (optional)

You can also record directly to `.mp4` or `.webm` from a terminal using the built-in `aurora-screencast` tool:

```bash
# Record the primary display at 30 fps with cursor (Ctrl+C to stop and finalize)
aurora-screencast --record ~/Pictures/Screenshots/demo.mp4 --fps 30 --overlay-cursor

# Record a logical region X,Y,W,H on a named output to WebM
aurora-screencast --record ~/Pictures/Screenshots/clip.webm --output eDP-1 --region 100,80,1280,720
```

> **Security boundary**: Screen capture uses the trusted-only `zwlr_screencopy_manager_v1` protocol restricted to signed system binaries (`aurora-shell`, `aurora-screencast`, `aurora-portal`). Sandboxed third-party applications cannot silently capture the screen outside desktop portals.

## Common Desktop Shortcuts

| Shortcut | Action |
| --- | --- |
| `Super + Space` | Open unified launcher (apps, settings, and file search) |
| `Super + Tab` | Open workspace overview |
| `Super + 1` … `Super + 9` | Switch to workspaces 1–9 |
| `Super + A` | Open Smart Centre (Quick Settings) |
| `Super + N` | Open Notifications |
| `Super + V` | Open clipboard history |
| `Super + L` | Lock screen |
| `PrintScreen` / `Super + Shift + S` | Open screenshot & recording toolbar (or stop recording) |
