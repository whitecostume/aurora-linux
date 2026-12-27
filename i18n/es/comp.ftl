# comp strings — es

switcher-title = Cambiar de ventana
switcher-release = Suelta Alt para cambiar

# L3 workspace overview and power failure labels
comp-power-failed-body = Consulta el registro del sistema para más detalles.
comp-overview-title = Espacios de trabajo
comp-overview-footer = Esc para cerrar · Arrastra miniaturas para asignar · Haz clic en una columna para cambiar
comp-overview-current = Actual
comp-overview-empty = Vacío
comp-overview-window-count = {
    $count ->
        [one] { $count } ventana
       *[other] { $count } ventanas
}
# B20 workspace management
comp-overview-add = + Nuevo espacio
comp-overview-added = Espacio { $index } creado
comp-overview-deleted = Espacio { $removed } eliminado
comp-overview-deleted-moved = {
    $count ->
        [one] Espacio { $removed } eliminado, { $count } ventana movida a { $target }
       *[other] Espacio { $removed } eliminado, { $count } ventanas movidas a { $target }
}
comp-overview-renamed = Espacio { $index } renombrado a «{ $name }»
comp-overview-name-cleared = Nombre del espacio { $index } borrado
