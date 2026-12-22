# Shared terms and common labels — French (fr)

-brand-name = Aurora
-term-dnd = Ne pas déranger
-term-workspace = Espace de travail

common-ok = OK
common-cancel = Annuler
common-close = Fermer
common-ai-confirm = Autoriser et exécuter
common-dnd = { -term-dnd }
common-workspace-title = { -term-workspace } { $index }
common-app-count = { $count ->
    [one] { $count } application
   *[other] { $count } applications
}

# ---- L2 shared catalogue ----

common-error-line = { $prefix }: { $error }
group-personal = Personnel
group-system = Système
group-connection = Connexion
group-security = Sécurité
group-about = À propos
page-appearance-label = Apparence
page-wallpaper-label = Fond d’écran
page-lock-label = Écran de verrouillage
page-display-label = Affichage
page-pointer-label = Pointeur
page-sound-label = Son
page-power-label = Alimentation
page-updates-label = Mises à jour
page-network-label = Réseau
page-bluetooth-label = Bluetooth
page-permissions-label = Autorisations
page-defaults-label = Applications par défaut
page-about-label = À propos
page-language-label = Langue
ime-unavailable = La méthode de saisie ne répond pas. Saisie directe activée.
today = Aujourd’hui
on = Activé
off = Désactivé
switcher-cancel = Annuler
ai-suggestion-archive = Ranger les téléchargements
    .chip = Ranger les téléchargements
ai-suggestion-display = Second écran
    .chip = Second écran
ai-suggestion-screenshot = Capture d’écran
    .chip = Capture d’écran
ai-suggestion-summarize = Résumer le dossier
    .chip = Résumer le dossier
ai-suggestion-duplicates = Trouver les doublons
    .chip = Trouver les doublons
ai-suggestion-organize = Trier par type
    .chip = Trier par type
locked = Verrouillé
lock-no-player = Aucun lecteur actif
page-drivers-label = Pilotes
page-startup-label = Applications au démarrage
page-storage-label = Stockage
page-printers-label = Imprimantes
page-accounts-label = Comptes
page-accessibility-label = Accessibilité
calendar-empty = Aucun événement ce jour-là
files-column-name = Nom
files-column-size = Taille
files-open = Ouvrir
files-open-folder = Ouvrir le dossier
files-cancel = Annuler

# ---- L4 date & relative-time templates ----

date-weekday-short-1 = lun.
date-weekday-short-2 = mar.
date-weekday-short-3 = mer.
date-weekday-short-4 = jeu.
date-weekday-short-5 = ven.
date-weekday-short-6 = sam.
date-weekday-short-7 = dim.
date-weekday-long-1 = lundi
date-weekday-long-2 = mardi
date-weekday-long-3 = mercredi
date-weekday-long-4 = jeudi
date-weekday-long-5 = vendredi
date-weekday-long-6 = samedi
date-weekday-long-7 = dimanche
date-weekday-lock-1 = lundi
date-weekday-lock-2 = mardi
date-weekday-lock-3 = mercredi
date-weekday-lock-4 = jeudi
date-weekday-lock-5 = vendredi
date-weekday-lock-6 = samedi
date-weekday-lock-7 = dimanche
date-month-1 = janvier
date-month-2 = février
date-month-3 = mars
date-month-4 = avril
date-month-5 = mai
date-month-6 = juin
date-month-7 = juillet
date-month-8 = août
date-month-9 = septembre
date-month-10 = octobre
date-month-11 = novembre
date-month-12 = décembre
date-month-short-1 = janv.
date-month-short-2 = févr.
date-month-short-3 = mars
date-month-short-4 = avr.
date-month-short-5 = mai
date-month-short-6 = juin
date-month-short-7 = juil.
date-month-short-8 = août
date-month-short-9 = sept.
date-month-short-10 = oct.
date-month-short-11 = nov.
date-month-short-12 = déc.
date-month-genitive-1 = janvier
date-month-genitive-2 = février
date-month-genitive-3 = mars
date-month-genitive-4 = avril
date-month-genitive-5 = mai
date-month-genitive-6 = juin
date-month-genitive-7 = juillet
date-month-genitive-8 = août
date-month-genitive-9 = septembre
date-month-genitive-10 = octobre
date-month-genitive-11 = novembre
date-month-genitive-12 = décembre
date-month-lock-1 = janvier
date-month-lock-2 = février
date-month-lock-3 = mars
date-month-lock-4 = avril
date-month-lock-5 = mai
date-month-lock-6 = juin
date-month-lock-7 = juillet
date-month-lock-8 = août
date-month-lock-9 = septembre
date-month-lock-10 = octobre
date-month-lock-11 = novembre
date-month-lock-12 = décembre
date-short-month-1 = 01
date-short-month-2 = 02
date-short-month-3 = 03
date-short-month-4 = 04
date-short-month-5 = 05
date-short-month-6 = 06
date-short-month-7 = 07
date-short-month-8 = 08
date-short-month-9 = 09
date-short-month-10 = 10
date-short-month-11 = 11
date-short-month-12 = 12
date-short-pad = yes
date-ribbon = { $weekday_short } { $day } { $month_short }
date-month-year = { $month_name } { $year }
date-greeter = { $weekday_lock } { $day } { $month_lock }
date-greeter-locked = { $date } · { $locked }
date-lock = { $weekday_lock } { $day } { $month_lock } { $year } · { $locked }
date-today = Aujourd’hui : { $day } { $month_genitive }
date-short = { $day }.{ $month }.{ $year }
date-relative-just-now = à l’instant
date-relative-minutes = { $count ->
    [one] il y a { $count } min
   *[other] il y a { $count } min
}
date-relative-hours = { $count ->
    [one] il y a { $count } h
   *[other] il y a { $count } h
}
date-relative-days = { $count ->
    [one] il y a { $count } j
   *[other] il y a { $count } j
}
