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
group-personal = Personal
group-system = Sistema
group-connection = Conectividad
group-security = Seguridad
group-about = Acerca de
page-appearance-label = Apariencia
page-wallpaper-label = Fondo de pantalla
page-lock-label = Pantalla de bloqueo
page-display-label = Pantalla
page-pointer-label = Puntero
page-sound-label = Sonido
page-power-label = Energía
page-updates-label = Actualizaciones
page-network-label = Red
page-bluetooth-label = Bluetooth
page-permissions-label = Permisos
page-defaults-label = Aplicaciones predeterminadas
page-about-label = Acerca de
page-language-label = Idioma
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
page-startup-label = Aplicaciones de inicio
page-storage-label = Almacenamiento
page-printers-label = Impresoras
page-accounts-label = Cuentas
page-accessibility-label = Accesibilidad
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
date-short = { $day }.{ $month }.{ $year }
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
