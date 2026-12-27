# comp strings — fr

switcher-title = Changer de fenêtre
switcher-release = Relâchez Alt pour changer

# L3 workspace overview and power failure labels
comp-power-failed-body = Consultez le journal système pour plus de détails.
comp-overview-title = Espaces de travail
comp-overview-footer = Échap pour fermer · Glissez les vignettes pour répartir · Cliquez sur une colonne
comp-overview-current = Actuel
comp-overview-empty = Vide
comp-overview-window-count = {
    $count ->
        [one] { $count } fenêtre
       *[other] { $count } fenêtres
}
# B20 workspace management
comp-overview-add = + Nouvel espace
comp-overview-added = Espace { $index } ajouté
comp-overview-deleted = Espace { $removed } supprimé
comp-overview-deleted-moved = {
    $count ->
        [one] Espace { $removed } supprimé, { $count } fenêtre déplacée vers { $target }
       *[other] Espace { $removed } supprimé, { $count } fenêtres déplacées vers { $target }
}
comp-overview-renamed = Espace { $index } renommé en « { $name } »
comp-overview-name-cleared = Nom de l’espace { $index } effacé
