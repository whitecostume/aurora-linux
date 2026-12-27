# comp strings — en

switcher-title = Switch windows
switcher-release = Release Alt to switch

# L3 workspace overview and power failure labels
comp-power-failed-body = Check the system log for details.
comp-overview-title = Workspaces
comp-overview-footer = Esc to close · Drag thumbnails to assign workspaces · Click a column to switch
comp-overview-current = Current
comp-overview-empty = Empty
comp-overview-window-count = {
    $count ->
        [one] { $count } window
       *[other] { $count } windows
}
# B20 workspace management
comp-overview-add = + New workspace
comp-overview-added = Added workspace { $index }
comp-overview-deleted = Removed workspace { $removed }
comp-overview-deleted-moved = {
    $count ->
        [one] Removed workspace { $removed }, moved { $count } window to { $target }
       *[other] Removed workspace { $removed }, moved { $count } windows to { $target }
}
comp-overview-renamed = Workspace { $index } renamed to “{ $name }”
comp-overview-name-cleared = Workspace { $index } name cleared
