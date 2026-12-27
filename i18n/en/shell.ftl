# shell strings — en

category-all = All
category-frequent = Frequent
category-productivity = Work
category-creative = Creative
category-system = System
source-apps = Apps
source-settings = Settings
source-files = Files
not-connected = Not connected
brightness = Brightness
volume = Volume
muted = Muted
wifi-offline = Offline · no network
connected = { $arg0 } · connected
fullscreen = Fullscreen
exit-fullscreen = Exit fullscreen
dock-settings = Settings
dock-trash = Trash
dock-launcher = Launcher · Ctrl K
app-menu-open = Open
app-menu-force-close = Force Close
app-menu-remove = Uninstall…
app-menu-develop = Open in Developer Mode
app-menu-pin = Pin to Dock
app-menu-unpin = Unpin from Dock
app-menu-quit = Quit
dock-background-running = { $arg0 } · Running in background
launcher-title = Applications
launcher-search = Search apps, files, settings, or ask Aurora AI…
launcher-recent = Recent
launcher-recent-note = Last 7 days
launcher-all-apps = All apps
launcher-app-count = {
    $count ->
        [one] { $count } app
       *[other] { $count } apps
}
launcher-hint-grid = ↑↓ select · Enter open · type to search
launcher-hint-search = ↑↓ select · Enter open · Esc close
launcher-more-results = {
    $count ->
        [one] { $count } more result
       *[other] { $count } more results
}
launcher-sources = Apps · Settings · Files
launcher-natural = Apps, files, settings and natural language
launcher-close = Close
launcher-ask-ai = Ask Aurora AI
launcher-ask-ai-query = Ask Aurora AI about “{ $arg0 }”
launcher-ai-preview = AI previews every action before asking
clipboard-title = Clipboard history
clipboard-note = Last 7 days · this device only
clipboard-clear = Clear
clipboard-empty = Clipboard is empty
clipboard-privacy = Clips stay on this device; AI reading needs separate approval.
clipboard-copying = Copying…
clipboard-copy-failed = Could not copy. Try again.
clipboard-unavailable = The clipboard is unavailable.
clipboard-copied = Copied
clipboard-enable = Enable history
clipboard-disable = Turn off & clear
clipboard-off = Clipboard history is off. Enable it to save new copies.
clip-image = Image
clip-text = Text
clip-link = Link
clip-command = Command
clip-path = Path
calendar-open = Open calendar →
drawer-title = Aurora Smart Centre
drawer-subtitle = Local + cloud · actions need approval
drawer-notifications = Notifications
drawer-quick = Quick settings
drawer-connections = Connections
drawer-stable = Stable
no-bluetooth-device = No device connected
ai-greeting = Hello, aurora
ai-question = What should I do?
ai-placeholder = Describe a task, or hold Space to talk
ai-preview-note = Every action is previewed and runs only after you agree
ai-error-heading = Execution failed
ai-running = Running · { $arg0 }
ai-steps-done = { $arg0 } of { $arg1 } steps done · { $arg2 }
ai-recent = Recently completed by AI
ai-empty = No AI actions yet
ai-context = Context
ai-desktop = Desktop
ai-no-focused-window = No focused window
ai-show-history = Show full history
ai-hide-history = Hide full history
ai-move-count = Moved { $arg0 } of { $arg1 } files
ai-moving = Moving { $arg0 }
ai-renaming = Renaming { $arg0 }
ai-undo = Undo
ai-run-background = Run in background
ai-modal-scope-files = These items are only moved or renamed inside folders you approve; every step is written to the audit log.
ai-undo-completed = Undone · { $arg0 }
notifications-dnd = Do Not Disturb
notifications-dnd-detail = Silence alerts, keep them in the centre
notifications-settings = Notification settings
notifications-clear-all = Clear all
notifications-empty = No notifications
notifications-empty-detail = New notifications appear here.
notifications-count = {
    $count ->
        [one] { $count } item
       *[other] { $count } items
}
notifications-earlier = Earlier
notifications-unread = { $arg0 } unread
notifications-mark-read = Mark all read
quick-bluetooth = Bluetooth
quick-dnd = Do Not Disturb
quick-media-empty = No media playing
quick-dark = Dark
quick-cast = Cast
quick-power-saving = Power saving
quick-all-settings = All settings
quick-lock = Lock
ai-service-unavailable = AI service unavailable
ai-history-read-failed = Could not read AI history
ai-not-running = The AI service is not running
ai-plan-failed = Could not request an AI plan
ai-disconnected = The AI service disconnected
ai-approval-failed = Could not open the approval prompt
ai-exec-failed = Could not execute the plan
ai-preparing = Preparing
ai-completed = Done · { $arg0 }
ai-executing = Running
ai-modal-title = Aurora AI wants to run an action
ai-modal-subtitle = Needs your approval · cancel any time
ai-modal-scope = Only affects your App Space; every step is written to the audit log.
ai-allow = Allow and run
ai-cancel = Cancel

# L3 session menu and crash dialog labels
session-lock = Lock screen
session-settings = Settings
session-overview = Window overview
session-account-local = Local account
session-hint-power-off = Seconds until shutdown · You can cancel
session-hint-restart = Seconds until restart · You can cancel
session-warning-unsaved = Unsaved documents may be lost.
session-power-now = Shut down now
crash-title = App closed unexpectedly
crash-ok = OK
crash-stack-show = Show stack
crash-stack-hide = Hide stack
crash-stack-select-all = Select all
crash-stack-copy = Copy
crash-stack-empty = No stack trace is available for this app.

launch-title = Unable to start app
launch-close = Close
launch-remove = Uninstall
launch-execution = Cannot run this file. Check permissions or reinstall.
launch-confirm = Uninstall app?
launch-description = The original download will be kept.
launch-cancel = Cancel
launch-architecture = Incompatible architecture. Package: { $pkg }. Computer: { $host }.
launch-damaged = Incomplete or damaged package. Download it again.
launch-space = Not enough disk space. Free up space and try again.

dock-unpin = Unpin
dock-show-all = Show all windows
dock-new-window = New window
dock-quit-all = Quit all
dock-unavailable = Preview unavailable
dock-minimized = Minimized
dock-workspace = Workspace { $arg0 }
dock-empty = No open windows

desktop-new = New Folder
desktop-terminal = Open Terminal Here
desktop-tidy = Clean Up
desktop-sort = Sort By
desktop-snap = Snap to Grid
desktop-left = Align Left
desktop-right = Align Right
desktop-wallpaper = Change Wallpaper…
desktop-set-wallpaper = Set as desktop wallpaper
desktop-wallpaper-error = Could not import the image. Check its format and dimensions.
desktop-name = Name
desktop-type = Type
desktop-modified = Date Modified
desktop-size = Size
desktop-open = Open
desktop-with = Open With…
desktop-rename = Rename
desktop-copy = Copy
desktop-reveal = Show in Files
desktop-trash = Move to Trash
desktop-permanent = Delete the selection permanently?
desktop-warning = These items will bypass the Trash and cannot be recovered.
desktop-delete = Delete permanently
desktop-failed = File operation failed. Check the name and permissions.
# B20 workspace ribbon menu & inline rename
workspace-menu-rename = Rename workspace…
workspace-menu-add = New workspace
workspace-menu-delete = Delete workspace
workspace-menu-move-hint = Windows→{ $target }
workspace-rename-title = Rename workspace { $index }
workspace-rename-clear-hint = Leave blank for number
workspace-rename-placeholder = Workspace { $index }
workspace-rename-save = Save
workspace-rename-cancel = Cancel
