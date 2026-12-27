# shell strings — it

category-all = Tutti
category-frequent = Frequenti
category-productivity = Lavoro
category-creative = Creatività
category-system = Sistema
source-apps = App
source-settings = Impostazioni
source-files = File
not-connected = Non connesso
brightness = Luminosità
volume = Volume
muted = Muto
wifi-offline = Offline · nessuna rete
connected = { $arg0 } · connesso
fullscreen = Schermo intero
exit-fullscreen = Esci da schermo intero
dock-settings = Impostazioni
dock-trash = Cestino
dock-launcher = Launcher · Ctrl K
app-menu-open = Apri
app-menu-force-close = Chiusura forzata
app-menu-remove = Disinstalla…
app-menu-develop = Apri in modalità sviluppo
app-menu-pin = Fissa al Dock
app-menu-unpin = Rimuovi dal Dock
app-menu-quit = Esci
dock-background-running = { $arg0 } · In background
launcher-title = Applicazioni
launcher-search = Cerca app, file, impostazioni o chiedi ad Aurora AI…
launcher-recent = Recenti
launcher-recent-note = Ultimi 7 giorni
launcher-all-apps = Tutte le app
launcher-app-count = {
    $count ->
        [one] { $count } app
       *[other] { $count } app
}
launcher-hint-grid = ↑↓ seleziona · Enter apri · digita per cercare
launcher-hint-search = ↑↓ seleziona · Enter apri · Esc chiudi
launcher-more-results = {
    $count ->
        [one] { $count } altro risultato
       *[other] altri { $count }
}
launcher-sources = App · Impostazioni · File
launcher-natural = App, file, impostazioni e linguaggio naturale
launcher-close = Chiudi
launcher-ask-ai = Chiedi ad Aurora AI
launcher-ask-ai-query = Chiedi ad Aurora AI di “{ $arg0 }”
launcher-ai-preview = L’IA mostra ogni azione prima della conferma
clipboard-title = Cronologia appunti
clipboard-note = Ultimi 7 giorni · solo questo dispositivo
clipboard-clear = Cancella
clipboard-empty = Gli appunti sono vuoti
clipboard-privacy = Il contenuto non viene inviato al cloud; l’IA chiede un permesso separato.
clipboard-copying = Copia in corso…
clipboard-copy-failed = Impossibile copiare. Riprova.
clipboard-unavailable = Gli appunti non sono disponibili.
clipboard-copied = Copiato
clipboard-enable = Attiva cronologia
clipboard-disable = Disattiva e svuota
clipboard-off = La cronologia è disattivata. Attivala per salvare le nuove copie.
clip-image = Immagine
clip-text = Testo
clip-link = Link
clip-command = Comando
clip-path = Percorso
calendar-open = Apri calendario →
drawer-title = Centro Aurora
drawer-subtitle = Locale + cloud · azioni da confermare
drawer-notifications = Notifiche
drawer-quick = Impostazioni rapide
drawer-connections = Connessioni
drawer-stable = Stabile
no-bluetooth-device = Nessun dispositivo connesso
ai-greeting = Ciao, aurora
ai-question = Cosa devo fare?
ai-placeholder = Descrivi un’attività o tieni premuto Spazio per parlare
ai-preview-note = Ogni azione viene mostrata e parte solo dopo il consenso
ai-error-heading = Esecuzione non riuscita
ai-running = In esecuzione · { $arg0 }
ai-steps-done = { $arg0 } di { $arg1 } passi completati · { $arg2 }
ai-recent = Completato di recente dall’IA
ai-empty = Nessuna azione dell’IA
ai-context = Contesto
ai-desktop = Desktop
ai-no-focused-window = Nessuna finestra attiva
ai-show-history = Mostra cronologia completa
ai-hide-history = Nascondi cronologia completa
ai-move-count = Spostati { $arg0 } file su { $arg1 }
ai-moving = Spostamento di { $arg0 }
ai-renaming = Rinomina di { $arg0 }
ai-undo = Annulla
ai-run-background = In background
ai-modal-scope-files = Questi elementi vengono spostati o rinominati solo nelle cartelle che approvi; ogni passo va nel registro di audit.
ai-undo-completed = Annullato · { $arg0 }
notifications-dnd = Non disturbare
notifications-dnd-detail = Silenzia gli avvisi e li conserva nel centro
notifications-settings = Impostazioni notifiche
notifications-clear-all = Cancella tutto
notifications-empty = Nessuna notifica
notifications-empty-detail = Le nuove notifiche vengono mostrate qui.
notifications-count = {
    $count ->
        [one] { $count } elemento
       *[other] { $count } elementi
}
notifications-earlier = Precedenti
notifications-unread = { $arg0 } non lette
notifications-mark-read = Segna tutte come lette
quick-bluetooth = Bluetooth
quick-dnd = DND
quick-media-empty = Nessun media in riproduzione
quick-dark = Scuro
quick-cast = Trasmetti
quick-power-saving = Risparmio energetico
quick-all-settings = Tutte le impostazioni
quick-lock = Blocca
ai-service-unavailable = Servizio IA non disponibile
ai-history-read-failed = Impossibile leggere la cronologia IA
ai-not-running = Il servizio IA non è in esecuzione
ai-plan-failed = Impossibile richiedere un piano IA
ai-disconnected = Servizio IA disconnesso
ai-approval-failed = Impossibile aprire la conferma
ai-exec-failed = Impossibile eseguire il piano
ai-preparing = Preparazione
ai-completed = Fatto · { $arg0 }
ai-executing = In esecuzione
ai-modal-title = Aurora AI chiede di eseguire un’azione
ai-modal-subtitle = Serve il tuo consenso · annullabile in ogni momento
ai-modal-scope = Riguarda solo il tuo App Space; ogni passo va nel registro di audit.
ai-allow = Consenti ed esegui
ai-cancel = Annulla

# L3 session menu and crash dialog labels
session-lock = Blocca schermo
session-settings = Impostazioni
session-overview = Panoramica finestre
session-account-local = Account locale
session-hint-power-off = Secondi allo spegnimento · Puoi annullare
session-hint-restart = Secondi al riavvio · Puoi annullare
session-warning-unsaved = I documenti non salvati potrebbero andare persi.
session-power-now = Spegni ora
crash-title = Chiusura imprevista dell’app
crash-ok = OK
crash-stack-show = Mostra stack
crash-stack-hide = Nascondi stack
crash-stack-select-all = Seleziona tutto
crash-stack-copy = Copia
crash-stack-empty = Nessuna traccia dello stack disponibile.

launch-title = Avvio non riuscito
launch-close = Chiudi
launch-remove = Disinstalla
launch-execution = Verifica i permessi del file o reinstalla l’app.
launch-confirm = Disinstallare l’app?
launch-description = Il file scaricato verrà conservato.
launch-cancel = Annulla
launch-architecture = Architettura incompatibile. Pacchetto: { $pkg }. Sistema: { $host }.
launch-damaged = Pacchetto incompleto o danneggiato. Scaricalo di nuovo.
launch-space = Spazio insufficiente. Libera spazio e riprova.

dock-unpin = Rimuovi dal Dock
dock-show-all = Mostra tutte le finestre
dock-new-window = Nuova finestra
dock-quit-all = Esci da tutto
dock-unavailable = Anteprima non disponibile
dock-minimized = Ridotta
dock-workspace = Spazio { $arg0 }
dock-empty = Nessuna finestra aperta

desktop-new = Nuova cartella
desktop-terminal = Apri qui il terminale
desktop-tidy = Riordina
desktop-sort = Ordina per
desktop-snap = Allinea alla griglia
desktop-left = Allinea a sinistra
desktop-right = Allinea a destra
desktop-wallpaper = Cambia sfondo…
desktop-set-wallpaper = Imposta come sfondo del desktop
desktop-wallpaper-error = Impossibile importare. Controlla formato e dimensioni.
desktop-name = Nome
desktop-type = Tipo
desktop-modified = Ultima modifica
desktop-size = Dimensioni
desktop-open = Apri
desktop-with = Apri con…
desktop-rename = Rinomina
desktop-copy = Copia
desktop-reveal = Mostra in File
desktop-trash = Sposta nel cestino
desktop-permanent = Eliminare la selezione per sempre?
desktop-warning = Gli elementi non passeranno dal cestino e non saranno recuperabili.
desktop-delete = Elimina
desktop-failed = Operazione non riuscita. Controlla nome e permessi.
# B20 workspace ribbon menu & inline rename
workspace-menu-rename = Rinomina spazio…
workspace-menu-add = Nuovo spazio di lavoro
workspace-menu-delete = Elimina spazio di lavoro
workspace-menu-move-hint = Finestre→{ $target }
workspace-rename-title = Rinomina spazio { $index }
workspace-rename-clear-hint = Vuoto per numero
workspace-rename-placeholder = Spazio { $index }
workspace-rename-save = Salva
workspace-rename-cancel = Annulla
