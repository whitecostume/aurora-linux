# Shared terms and common labels — Italian (it)

-brand-name = Aurora
-term-dnd = Non disturbare
-term-workspace = Spazio di lavoro

common-ok = OK
common-cancel = Annulla
common-close = Chiudi
common-ai-confirm = Consenti ed esegui
common-dnd = { -term-dnd }
common-workspace-title = { -term-workspace } { $index }
common-app-count = { $count ->
    [one] { $count } app
   *[other] { $count } app
}

# ---- L2 shared catalogue ----

common-error-line = { $prefix }: { $error }
group-personal = ASPETTO
group-system = HARDWARE
group-connection = RETE E INPUT
group-security = APP E SICUREZZA
group-about = SISTEMA
page-appearance-label = Aspetto e sfondo
    .keywords = tema scuro chiaro accento animazioni
page-wallpaper-label = Sfondo
    .keywords = sfondo immagine
page-lock-label = Blocco e account
    .keywords = sblocco password schermo
page-display-label = Schermo
    .keywords = risoluzione scala schermo monitor
page-pointer-label = Tastiera e mouse
    .keywords = mouse touchpad velocità cursore
page-sound-label = Audio
    .keywords = audio volume uscita altoparlante
page-power-label = Alimentazione
    .keywords = sospensione batteria energia
page-updates-label = Aggiornamenti
    .keywords = aggiornamento sistema software
page-network-label = Rete
    .keywords = wifi wi-fi internet rete
page-bluetooth-label = Bluetooth e dispositivi
    .keywords = cuffie abbinamento wireless
page-permissions-label = App e permessi
    .keywords = sandbox sicurezza privacy
page-defaults-label = App predefinite
    .keywords = apri con file predefinite
page-about-label = Info e aggiornamenti
    .keywords = versione informazioni hardware
page-language-label = Lingua e input
    .keywords = lingua regione locale italiano
ime-unavailable = Il metodo di input non risponde. Inserimento diretto attivato.
today = Oggi
on = Attivo
off = Disattivato
switcher-cancel = Annulla
ai-suggestion-archive = Riordina Download
    .chip = Riordina Download
ai-suggestion-display = Secondo schermo
    .chip = Secondo schermo
ai-suggestion-screenshot = Screenshot
    .chip = Screenshot
ai-suggestion-summarize = Riepiloga cartella
    .chip = Riepiloga cartella
ai-suggestion-duplicates = Trova duplicati
    .chip = Trova duplicati
ai-suggestion-organize = Ordina per tipo
    .chip = Ordina per tipo
locked = Bloccato
lock-no-player = Nessun lettore attivo
page-drivers-label = Driver
    .keywords = grafica GPU NVIDIA AMD Intel
page-startup-label = Avvio automatico
    .keywords = avvio automatico accesso
page-storage-label = Archiviazione
    .keywords = disco capacità spazio unità
page-printers-label = Stampanti
    .keywords = stampa stampante IPP CUPS
page-accounts-label = Account
    .keywords = utente password accesso amministratore
page-accessibility-label = Accessibilità
    .keywords = contrasto dimensione testo tastiera accessibilità
calendar-empty = Nessun evento
files-column-name = Nome
files-column-size = Dimensione
files-open = Apri
files-open-folder = Apri cartella
files-cancel = Annulla

# ---- L4 date & relative-time templates ----

date-weekday-short-1 = lun
date-weekday-short-2 = mar
date-weekday-short-3 = mer
date-weekday-short-4 = gio
date-weekday-short-5 = ven
date-weekday-short-6 = sab
date-weekday-short-7 = dom
date-weekday-long-1 = lunedì
date-weekday-long-2 = martedì
date-weekday-long-3 = mercoledì
date-weekday-long-4 = giovedì
date-weekday-long-5 = venerdì
date-weekday-long-6 = sabato
date-weekday-long-7 = domenica
date-weekday-lock-1 = lunedì
date-weekday-lock-2 = martedì
date-weekday-lock-3 = mercoledì
date-weekday-lock-4 = giovedì
date-weekday-lock-5 = venerdì
date-weekday-lock-6 = sabato
date-weekday-lock-7 = domenica
date-month-1 = gennaio
date-month-2 = febbraio
date-month-3 = marzo
date-month-4 = aprile
date-month-5 = maggio
date-month-6 = giugno
date-month-7 = luglio
date-month-8 = agosto
date-month-9 = settembre
date-month-10 = ottobre
date-month-11 = novembre
date-month-12 = dicembre
date-month-short-1 = gen
date-month-short-2 = feb
date-month-short-3 = mar
date-month-short-4 = apr
date-month-short-5 = mag
date-month-short-6 = giu
date-month-short-7 = lug
date-month-short-8 = ago
date-month-short-9 = set
date-month-short-10 = ott
date-month-short-11 = nov
date-month-short-12 = dic
date-month-genitive-1 = gennaio
date-month-genitive-2 = febbraio
date-month-genitive-3 = marzo
date-month-genitive-4 = aprile
date-month-genitive-5 = maggio
date-month-genitive-6 = giugno
date-month-genitive-7 = luglio
date-month-genitive-8 = agosto
date-month-genitive-9 = settembre
date-month-genitive-10 = ottobre
date-month-genitive-11 = novembre
date-month-genitive-12 = dicembre
date-month-lock-1 = gennaio
date-month-lock-2 = febbraio
date-month-lock-3 = marzo
date-month-lock-4 = aprile
date-month-lock-5 = maggio
date-month-lock-6 = giugno
date-month-lock-7 = luglio
date-month-lock-8 = agosto
date-month-lock-9 = settembre
date-month-lock-10 = ottobre
date-month-lock-11 = novembre
date-month-lock-12 = dicembre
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
date-today = Oggi: { $day } { $month_genitive }
date-short = { $day }/{ $month }/{ $year }
date-relative-just-now = proprio ora
date-relative-minutes = { $count ->
    [one] { $count } min fa
   *[other] { $count } min fa
}
date-relative-hours = { $count ->
    [one] { $count } h fa
   *[other] { $count } h fa
}
date-relative-days = { $count ->
    [one] 1 giorno fa
   *[other] { $count } giorni fa
}

# L3 shared narrow weekdays and power action labels
date-weekday-narrow-mon = Lun
date-weekday-narrow-tue = Mar
date-weekday-narrow-wed = Mer
date-weekday-narrow-thu = Gio
date-weekday-narrow-fri = Ven
date-weekday-narrow-sat = Sab
date-weekday-narrow-sun = Dom
power-sleep = Sospendi
power-restart = Riavvia
power-off = Spegni
power-confirm-off = Spegnere?
power-confirm-restart = Riavviare?
power-action-failed = Azione di alimentazione non riuscita

# L3 shared category, default app, audio, clipboard, file-kind, and search labels
cat-all = Tutte
cat-frequent = Frequenti
cat-productivity = Produttività
cat-creative = Creatività
cat-system = Sistema
default-app-none = Nessuna app
default-app-first-match = { $name } (prima corrispondenza)
audio-muted = Muto
clip-kind-text = Testo
clip-kind-link = Link
clip-kind-command = Comando
clip-kind-path = Percorso
clip-kind-image = Immagine
file-kind-folder = Cartella
file-kind-text = Testo
file-kind-extension = File { $ext }
search-source-app = App
search-source-setting = Impostazioni
search-source-file = File
search-recent-parent = Recenti · { $parent }

page-input-method-label = Metodo di input
    .keywords = input pinyin shuangpin dizionario fcitx5
page-keyboard-label = Tastiera

# UF22 Round 6 · Flagship Chinese IME
ime-menu-pin = Fissa candidato
ime-menu-add-phrase = Aggiungi frase personale
ime-menu-delete = Elimina voce
ime-cloud-tag = Cloud
ime-lang-zh = CN
ime-lang-en = EN
ime-punct-zh = 。
ime-punct-en = .
ime-trad-sim = SC
ime-trad-trad = TC
ime-mode-pinyin = Pinyin
ime-mode-flypy = Flypy
ime-mode-sogou = Sogou
ime-mode-mspy = MS
ime-mode-abc = ABC
ime-mode-cloud = Cloud
ime-mode-safe = Sicuro
ime-mode-english = Inglese
