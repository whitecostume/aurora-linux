# comp strings — it

switcher-title = Cambia finestra
switcher-release = Rilascia Alt per cambiare

# L3 workspace overview and power failure labels
comp-power-failed-body = Controlla il registro di sistema per i dettagli.
comp-overview-title = Spazi di lavoro
comp-overview-footer = Esc per chiudere · Trascina le miniature per spostarle · Clicca una colonna per cambiare
comp-overview-current = Attuale
comp-overview-empty = Vuoto
comp-overview-window-count = {
    $count ->
        [one] { $count } finestra
       *[other] { $count } finestre
}
# B20 workspace management
comp-overview-add = + Nuovo spazio di lavoro
comp-overview-added = Spazio di lavoro { $index } creato
comp-overview-deleted = Spazio di lavoro { $removed } eliminato
comp-overview-deleted-moved = {
    $count ->
        [one] Spazio { $removed } eliminato, { $count } finestra spostata in { $target }
       *[other] Spazio { $removed } eliminato, { $count } finestre spostate in { $target }
}
comp-overview-renamed = Spazio { $index } rinominato in «{ $name }»
comp-overview-name-cleared = Nome spazio { $index } rimosso
