# Shared terms and common labels — Spanish (es)

-brand-name = Aurora
-term-dnd = No molestar
-term-workspace = Espacio de trabajo

common-ok = Aceptar
common-cancel = Cancelar
common-close = Cerrar
common-ai-confirm = Permitir y ejecutar
common-dnd = { -term-dnd }
common-workspace-title = { -term-workspace } { $index }
common-app-count = { $count ->
    [one] { $count } aplicación
   *[other] { $count } aplicaciones
}

# ---- L2 shared catalogue ----

common-error-line = { $prefix }: { $error }
group-personal = APARIENCIA
group-system = HARDWARE
group-connection = RED Y ENTRADA
group-security = APPS Y SEGURIDAD
group-about = SISTEMA
page-appearance-label = Apariencia y fondo
    .keywords = tema oscuro claro acento animaciones
page-wallpaper-label = Fondo de pantalla
    .keywords = fondo imagen
page-lock-label = Bloqueo y cuentas
    .keywords = desbloquear contraseña pantalla
page-display-label = Pantalla
    .keywords = resolución escala pantalla monitor
page-pointer-label = Teclado y ratón
    .keywords = ratón panel táctil velocidad cursor
page-sound-label = Sonido
    .keywords = audio volumen salida altavoz
page-power-label = Energía
    .keywords = suspender batería energía
page-updates-label = Actualizaciones
    .keywords = actualización sistema software
page-network-label = Red
    .keywords = wifi wi-fi internet red
page-bluetooth-label = Bluetooth y dispositivos
    .keywords = auriculares emparejar inalámbrico
page-permissions-label = Apps y permisos
    .keywords = aislamiento seguridad privacidad
page-defaults-label = Aplicaciones predeterminadas
    .keywords = abrir con archivos predeterminadas
page-about-label = Acerca de y actualizaciones
    .keywords = versión información hardware
page-language-label = Idioma y entrada
    .keywords = idioma región configuración regional español
ime-unavailable = El método de entrada no responde. Se activó la entrada directa.
today = Hoy
on = Activado
off = Desactivado
switcher-cancel = Cancelar
ai-suggestion-archive = Ordenar descargas
    .chip = Ordenar descargas
ai-suggestion-display = Segunda pantalla
    .chip = Segunda pantalla
ai-suggestion-screenshot = Captura de pantalla
    .chip = Captura de pantalla
ai-suggestion-summarize = Resumir carpeta
    .chip = Resumir carpeta
ai-suggestion-duplicates = Buscar duplicados
    .chip = Buscar duplicados
ai-suggestion-organize = Organizar por tipo
    .chip = Organizar por tipo
locked = Bloqueado
lock-no-player = Ningún reproductor activo
page-drivers-label = Controladores
    .keywords = gráficos GPU NVIDIA AMD Intel
page-startup-label = Aplicaciones de inicio
    .keywords = inicio automático sesión
page-storage-label = Almacenamiento
    .keywords = disco capacidad espacio unidad
page-printers-label = Impresoras
    .keywords = imprimir impresora IPP CUPS
page-accounts-label = Cuentas
    .keywords = usuario contraseña inicio administrador
page-accessibility-label = Accesibilidad
    .keywords = contraste tamaño de texto teclado accesibilidad
calendar-empty = No hay eventos para este día
files-column-name = Nombre
files-column-size = Tamaño
files-open = Abrir
files-open-folder = Abrir carpeta
files-cancel = Cancelar

# ---- L4 date & relative-time templates ----

date-weekday-short-1 = lun
date-weekday-short-2 = mar
date-weekday-short-3 = mié
date-weekday-short-4 = jue
date-weekday-short-5 = vie
date-weekday-short-6 = sáb
date-weekday-short-7 = dom
date-weekday-long-1 = lunes
date-weekday-long-2 = martes
date-weekday-long-3 = miércoles
date-weekday-long-4 = jueves
date-weekday-long-5 = viernes
date-weekday-long-6 = sábado
date-weekday-long-7 = domingo
date-weekday-lock-1 = lunes
date-weekday-lock-2 = martes
date-weekday-lock-3 = miércoles
date-weekday-lock-4 = jueves
date-weekday-lock-5 = viernes
date-weekday-lock-6 = sábado
date-weekday-lock-7 = domingo
date-month-1 = enero
date-month-2 = febrero
date-month-3 = marzo
date-month-4 = abril
date-month-5 = mayo
date-month-6 = junio
date-month-7 = julio
date-month-8 = agosto
date-month-9 = septiembre
date-month-10 = octubre
date-month-11 = noviembre
date-month-12 = diciembre
date-month-short-1 = ene
date-month-short-2 = feb
date-month-short-3 = mar
date-month-short-4 = abr
date-month-short-5 = may
date-month-short-6 = jun
date-month-short-7 = jul
date-month-short-8 = ago
date-month-short-9 = sep
date-month-short-10 = oct
date-month-short-11 = nov
date-month-short-12 = dic
date-month-genitive-1 = enero
date-month-genitive-2 = febrero
date-month-genitive-3 = marzo
date-month-genitive-4 = abril
date-month-genitive-5 = mayo
date-month-genitive-6 = junio
date-month-genitive-7 = julio
date-month-genitive-8 = agosto
date-month-genitive-9 = septiembre
date-month-genitive-10 = octubre
date-month-genitive-11 = noviembre
date-month-genitive-12 = diciembre
date-month-lock-1 = enero
date-month-lock-2 = febrero
date-month-lock-3 = marzo
date-month-lock-4 = abril
date-month-lock-5 = mayo
date-month-lock-6 = junio
date-month-lock-7 = julio
date-month-lock-8 = agosto
date-month-lock-9 = septiembre
date-month-lock-10 = octubre
date-month-lock-11 = noviembre
date-month-lock-12 = diciembre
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
date-ribbon = { $weekday_short }, { $day } { $month_short }
date-month-year = { $month_name } de { $year }
date-greeter = { $weekday_lock }, { $day } de { $month_lock }
date-greeter-locked = { $date } · { $locked }
date-lock = { $weekday_lock }, { $day } de { $month_lock } de { $year } · { $locked }
date-today = Hoy: { $day } de { $month_genitive }
date-short = { $day }/{ $month }/{ $year }
date-relative-just-now = ahora mismo
date-relative-minutes = { $count ->
    [one] hace { $count } min
   *[other] hace { $count } min
}
date-relative-hours = { $count ->
    [one] hace { $count } h
   *[other] hace { $count } h
}
date-relative-days = { $count ->
    [one] hace { $count } d
   *[other] hace { $count } d
}

# L3 shared narrow weekdays and power action labels
date-weekday-narrow-mon = Lun
date-weekday-narrow-tue = Mar
date-weekday-narrow-wed = Mié
date-weekday-narrow-thu = Jue
date-weekday-narrow-fri = Vie
date-weekday-narrow-sat = Sáb
date-weekday-narrow-sun = Dom
power-sleep = Suspender
power-restart = Reiniciar
power-off = Apagar
power-confirm-off = ¿Apagar?
power-confirm-restart = ¿Reiniciar?
power-action-failed = Error en la acción de energía

# L3 shared category, default app, audio, clipboard, file-kind, and search labels
cat-all = Todas
cat-frequent = Frecuentes
cat-productivity = Productividad
cat-creative = Creatividad
cat-system = Sistema
default-app-none = Sin aplicación
default-app-first-match = { $name } (primera coincidencia)
audio-muted = Silenciado
clip-kind-text = Texto
clip-kind-link = Enlace
clip-kind-command = Comando
clip-kind-path = Ruta
clip-kind-image = Imagen
file-kind-folder = Carpeta
file-kind-text = Texto
file-kind-extension = Archivo { $ext }
search-source-app = Apps
search-source-setting = Ajustes
search-source-file = Archivos
search-recent-parent = Recientes · { $parent }

page-input-method-label = Método de entrada
    .keywords = entrada pinyin shuangpin diccionario fcitx5
page-keyboard-label = Teclado

# UF22 Round 6 · Flagship Chinese IME
ime-menu-pin = Fijar candidato
ime-menu-add-phrase = Añadir frase personalizada
ime-menu-delete = Eliminar entrada
ime-cloud-tag = Nube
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
ime-mode-cloud = Nube
ime-mode-safe = Seguro
ime-mode-english = Inglés
