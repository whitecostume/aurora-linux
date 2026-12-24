# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = App locale · { $kind }
installer-phase-metadata = Lettura dei dati dell’app
installer-phase-register = Registrazione dell’app
installer-progress-copied = { $percent }% copiato · Installazione per il tuo account

installer-checking-title = Verifica del file
installer-checking-description = Lettura del tipo e delle dimensioni. L’app non verrà avviata.
installer-checking-status = Lettura del file locale
installer-checking-detail = Potrai confermare l’installazione dopo la verifica.
installer-checking-secondary = Annulla
installer-checking-primary = Verifica

installer-confirm-title = Installare questa app?
installer-confirm-description = Installa solo app da fonti attendibili. L’installazione non avvia l’app.
installer-confirm-status = Installa per il tuo account
installer-confirm-detail = L’app sarà nel launcher. Rete e file restano soggetti ai permessi del sistema.
installer-confirm-secondary = Annulla
installer-confirm-primary = Installa

installer-replace-title = Sostituire l’app installata?
installer-replace-description = Esiste un’app con questo nome di file. In caso di errore verrà conservata la versione attuale.
installer-replace-status = Sostituisci solo questa app
installer-replace-detail = Le altre app e il file scaricato originale restano invariati.
installer-replace-secondary = Annulla
installer-replace-primary = Sostituisci

installer-installing-title = Installazione dell’app
installer-installing-description = Preparazione di una copia locale. Tieni aperta questa finestra.
installer-installing-status = Copia del file dell’app
installer-installing-secondary = Annulla
installer-installing-primary = Installazione

installer-success-title = Installazione completata
installer-success-description = L’app è nel launcher. Il file scaricato originale è invariato.
installer-success-status = Pronta per l’avvio
installer-success-detail = L’app userà i permessi definiti dal sistema.
installer-success-secondary = Chiudi
installer-success-primary = Apri app

installer-error-title = Installazione non riuscita
installer-error-description = Impossibile completare l’installazione. La versione precedente è invariata.
installer-error-status = Controlla il file e riprova
installer-error-detail = Il file non è valido o leggibile, oppure la cartella non è scrivibile.
installer-error-secondary = Chiudi
installer-error-primary = Riprova

installer-cancel-confirm-title = Annullare l’installazione?
installer-cancel-confirm-description = L’installazione verrà interrotta. La versione installata sarà conservata.
installer-cancel-confirm-status = Installazione in pausa
installer-cancel-confirm-detail = Continua oppure annulla e rimuovi i file temporanei.
installer-cancel-confirm-secondary = Continua
installer-cancel-confirm-primary = Annulla install.

installer-cancelled-title = Installazione annullata
installer-cancelled-description = File temporanei rimossi. La versione precedente è invariata.
installer-cancelled-status = Nessuna nuova app installata
installer-cancelled-detail = Puoi riprovare o chiudere questa finestra.
installer-cancelled-secondary = Chiudi
installer-cancelled-primary = Riprova

installer-flatpak-title = Installazione app
installer-flatpak-runtime = Runtime
installer-flatpak-permissions = Permessi richiesti
installer-flatpak-unknown = I permessi sono definiti dal pacchetto remoto.
installer-flatpak-none = L’anteprima non elenca permessi.
installer-flatpak-replace = Questo ramo è già installato. Conferma per aggiornarlo.
installer-flatpak-installing = Installazione di Flatpak e del runtime necessario.
installer-flatpak-resolve = Risoluzione dipendenze
installer-flatpak-download = Download
installer-flatpak-deploy = Distribuzione
installer-flatpak-scope = Installa per il tuo account
installer-flatpak-cancel-description = La distribuzione potrebbe essere in corso. Conferma per chiedere di interromperla.
installer-flatpak-cancel-detail = Le dipendenze già installate potrebbero rimanere.
installer-flatpak-cancel-status = Annulla installazione
installer-flatpak-cancelled = Flatpak ha interrotto l’installazione.
installer-flatpak-cancelled-status = Installazione interrotta
installer-flatpak-cancelled-detail = Riprova o chiudi la finestra.
installer-flatpak-failed = Flatpak non ha completato l’installazione.
installer-flatpak-error = Controlla i dettagli e riprova
installer-flatpak-error-detail = Impossibile installare il pacchetto selezionato.
installer-flatpak-runtime-success = Il runtime è installato.
installer-perm-network = Accesso alla rete
installer-perm-home = Accesso completo alla cartella personale
installer-perm-wayland = Display Wayland

installer-blocked-title = Installazione non riuscita
installer-blocked-description = Verifica la compatibilità e lo spazio disponibile.
installer-blocked-status = Problemi da risolvere prima di installare
installer-blocked-architecture = Architettura incompatibile. Pacchetto: { $pkg }. Sistema: { $host }.
installer-blocked-damaged = Pacchetto incompleto o danneggiato. Scaricalo di nuovo.
installer-blocked-space = Spazio insufficiente. Libera spazio e riprova.
