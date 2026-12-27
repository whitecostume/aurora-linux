# comp strings — de

switcher-title = Fenster wechseln
switcher-release = Alt loslassen, um zu wechseln

# L3 workspace overview and power failure labels
comp-power-failed-body = Weitere Informationen finden Sie im Systemprotokoll.
comp-overview-title = Arbeitsflächen
comp-overview-footer = Esc zum Schließen · Vorschaubilder ziehen zum Zuordnen · Spalte klicken zum Wechseln
comp-overview-current = Aktuell
comp-overview-empty = Leer
comp-overview-window-count = {
    $count ->
        [one] { $count } Fenster
       *[other] { $count } Fenster
}
# B20 workspace management
comp-overview-add = + Neue Arbeitsfläche
comp-overview-added = Arbeitsfläche { $index } erstellt
comp-overview-deleted = Arbeitsfläche { $removed } entfernt
comp-overview-deleted-moved = {
    $count ->
        [one] Arbeitsfläche { $removed } entfernt, { $count } Fenster nach { $target } verschoben
       *[other] Arbeitsfläche { $removed } entfernt, { $count } Fenster nach { $target } verschoben
}
comp-overview-renamed = Arbeitsfläche { $index } in „{ $name }“ umbenannt
comp-overview-name-cleared = Name von Arbeitsfläche { $index } zurückgesetzt
