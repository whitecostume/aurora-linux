# shell strings — es

category-all = Todo
category-frequent = Frecuente
category-productivity = Trabajo
category-creative = Creativo
category-system = Sistema
source-apps = Aplicaciones
source-settings = Ajustes
source-files = Archivos
not-connected = No conectado
brightness = Brillo
volume = Volumen
muted = Mudo
wifi-offline = Sin conexión · sin red
connected = { $arg0 } · conectado
fullscreen = Pantalla completa
exit-fullscreen = Salir de pantalla completa
dock-settings = Ajustes
dock-trash = Papelera
dock-launcher = Lanzador · Ctrl K
app-menu-open = Abrir
app-menu-force-close = Forzar cierre
app-menu-remove = Desinstalar…
app-menu-develop = Abrir en modo desarrollo
app-menu-pin = Fijar al Dock
app-menu-unpin = Desfijar del Dock
app-menu-quit = Salir
dock-background-running = { $arg0 } · En segundo plano
launcher-title = Aplicaciones
launcher-search = Buscar apps, archivos, ajustes o preguntar a Aurora AI…
launcher-recent = Recientes
launcher-recent-note = Últimos 7 días
launcher-all-apps = Todas las apps
launcher-app-count = {
    $count ->
        [one] { $count } app
       *[other] { $count } apps
}
launcher-hint-grid = ↑↓ seleccionar · Enter abrir · escribir para buscar
launcher-hint-search = ↑↓ seleccionar · Enter abrir · Esc cerrar
launcher-more-results = {
    $count ->
        [one] { $count } más
       *[other] { $count } más
}
launcher-sources = Aplicaciones · Ajustes · Archivos
launcher-natural = Apps, archivos, ajustes y lenguaje natural
launcher-close = Cerrar
launcher-ask-ai = Preguntar a Aurora AI
launcher-ask-ai-query = Entregar «{ $arg0 }» a Aurora AI
launcher-ai-preview = La IA muestra cada acción antes de confirmar
clipboard-title = Historial del portapapeles
clipboard-note = Últimos 7 días · solo este dispositivo
clipboard-clear = Limpiar
clipboard-empty = El portapapeles está vacío
clipboard-privacy = El contenido no se sube a la nube; la IA pide permiso aparte.
clipboard-copying = Copiando…
clipboard-copy-failed = No se pudo copiar. Inténtalo de nuevo.
clipboard-unavailable = El portapapeles no está disponible.
clipboard-copied = Copiado
clipboard-enable = Activar historial
clipboard-disable = Desactivar y borrar
clipboard-off = El historial está desactivado. Actívalo para guardar nuevas copias.
clip-image = Imagen
clip-text = Texto
clip-link = Enlace
clip-command = Comando
clip-path = Ruta
calendar-open = Abrir calendario →
drawer-title = Centro Aurora
drawer-subtitle = Local + nube · acciones con confirmación
drawer-notifications = Notificaciones
drawer-quick = Ajustes rápidos
drawer-connections = Conexiones
drawer-stable = Estable
no-bluetooth-device = Ningún dispositivo conectado
ai-greeting = Hola, aurora
ai-question = ¿Qué quieres hacer?
ai-placeholder = Describe una tarea o mantén Espacio para hablar
ai-preview-note = Cada acción se muestra y se ejecuta tras tu consentimiento
ai-error-heading = Error de ejecución
ai-running = En curso · { $arg0 }
ai-steps-done = { $arg0 } de { $arg1 } pasos · { $arg2 }
ai-recent = Reciente por la IA
ai-empty = Aún no hay acciones de IA
ai-context = Contexto
ai-desktop = Escritorio
ai-no-focused-window = Ninguna ventana enfocada
ai-show-history = Mostrar historial completo
ai-hide-history = Ocultar historial completo
ai-move-count = { $arg0 } de { $arg1 } archivos movidos
ai-moving = Moviendo { $arg0 }
ai-renaming = Renombrando { $arg0 }
ai-undo = Deshacer
ai-run-background = Segundo plano
ai-modal-scope-files = Estos elementos solo se mueven o renombran dentro de las carpetas que apruebes; cada paso se audita.
ai-undo-completed = Deshecho · { $arg0 }
notifications-dnd = No molestar
notifications-dnd-detail = Silencia avisos y los conserva en el centro
notifications-settings = Ajustes de notificaciones
notifications-clear-all = Borrar todo
notifications-empty = No hay notificaciones
notifications-empty-detail = Las nuevas notificaciones aparecen aquí.
notifications-count = {
    $count ->
        [one] { $count } elemento
       *[other] { $count } elementos
}
notifications-earlier = Anteriores
notifications-unread = { $arg0 } sin leer
notifications-mark-read = Marcar todo como leído
quick-bluetooth = Bluetooth
quick-dnd = No molestar
quick-media-empty = Sin reproducción
quick-dark = Oscuro
quick-cast = Transmitir
quick-power-saving = Ahorro de energía
quick-all-settings = Todos los ajustes
quick-lock = Bloquear
ai-service-unavailable = Servicio de IA no disponible
ai-history-read-failed = No se pudo leer el historial de IA
ai-not-running = El servicio de IA no está activo
ai-plan-failed = No se pudo solicitar un plan de IA
ai-disconnected = Servicio de IA desconectado
ai-approval-failed = No se pudo abrir la confirmación
ai-exec-failed = No se pudo ejecutar el plan
ai-preparing = Preparando
ai-completed = Hecho · { $arg0 }
ai-executing = En curso
ai-modal-title = Aurora AI solicita ejecutar una acción
ai-modal-subtitle = Se necesita tu confirmación · cancelable cuando quieras
ai-modal-scope = Solo afecta a tu App Space; cada paso se audita.
ai-allow = Permitir y ejecutar
ai-cancel = Cancelar

# L3 session menu and crash dialog labels
session-lock = Bloquear pantalla
session-settings = Ajustes
session-overview = Vista de ventanas
session-account-local = Cuenta local
session-hint-power-off = Segundos hasta apagar · Puedes cancelar
session-hint-restart = Segundos hasta reiniciar · Puedes cancelar
session-warning-unsaved = Puedes perder los documentos sin guardar.
session-power-now = Apagar ahora
crash-title = La app se cerró inesperadamente
crash-ok = Aceptar
crash-stack-show = Mostrar pila
crash-stack-hide = Ocultar pila
crash-stack-select-all = Seleccionar todo
crash-stack-copy = Copiar
crash-stack-empty = No hay un seguimiento de pila disponible.

launch-title = Error al iniciar
launch-close = Cerrar
launch-remove = Desinstalar
launch-execution = Comprueba los permisos o reinstala la aplicación.
launch-confirm = ¿Desinstalar la aplicación?
launch-description = Se conservará el archivo descargado.
launch-cancel = Cancelar
launch-architecture = Arquitectura incompatible. Paquete: { $pkg }. Sistema: { $host }.
launch-damaged = Paquete incompleto o dañado. Vuelve a descargarlo.
launch-space = Espacio insuficiente. Libera espacio y vuelve a intentarlo.

dock-unpin = Desfijar
dock-show-all = Mostrar todas las ventanas
dock-new-window = Nueva ventana
dock-quit-all = Salir de todo
dock-unavailable = Vista previa no disponible
dock-minimized = Minimizada
dock-workspace = Escritorio { $arg0 }
dock-empty = No hay ventanas abiertas

desktop-new = Nueva carpeta
desktop-terminal = Abrir terminal aquí
desktop-tidy = Organizar
desktop-sort = Ordenar por
desktop-snap = Ajustar a la cuadrícula
desktop-left = Alinear a la izquierda
desktop-right = Alinear a la derecha
desktop-wallpaper = Cambiar fondo…
desktop-set-wallpaper = Establecer como fondo de escritorio
desktop-wallpaper-error = No se pudo importar. Comprueba el formato y las dimensiones.
desktop-name = Nombre
desktop-type = Tipo
desktop-modified = Última modificación
desktop-size = Tamaño
desktop-open = Abrir
desktop-with = Abrir con…
desktop-rename = Renombrar
desktop-copy = Copiar
desktop-reveal = Mostrar en Archivos
desktop-trash = Mover a la papelera
desktop-permanent = ¿Eliminar la selección para siempre?
desktop-warning = Los elementos no irán a la papelera y no se podrán recuperar.
desktop-delete = Eliminar
desktop-failed = Error al operar con archivos. Comprueba el nombre y los permisos.
# B20 workspace ribbon menu & inline rename
workspace-menu-rename = Renombrar espacio…
workspace-menu-add = Nuevo espacio
workspace-menu-delete = Eliminar espacio
workspace-menu-move-hint = Ventanas→{ $target }
workspace-rename-title = Renombrar espacio { $index }
workspace-rename-clear-hint = Vacío para número
workspace-rename-placeholder = Espacio { $index }
workspace-rename-save = Guardar
workspace-rename-cancel = Cancelar
