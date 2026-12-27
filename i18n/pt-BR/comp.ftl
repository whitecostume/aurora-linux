# comp strings — pt-BR

switcher-title = Alternar entre janelas
switcher-release = Solte Alt para alternar

# L3 workspace overview and power failure labels
comp-power-failed-body = Consulte o log do sistema para mais detalhes.
comp-overview-title = Espaços de trabalho
comp-overview-footer = Esc para fechar · Arraste miniaturas para mover · Clique em uma coluna para alternar
comp-overview-current = Atual
comp-overview-empty = Vazio
comp-overview-window-count = {
    $count ->
        [one] { $count } janela
       *[other] { $count } janelas
}
# B20 workspace management
comp-overview-add = + Novo espaço
comp-overview-added = Espaço { $index } criado
comp-overview-deleted = Espaço { $removed } removido
comp-overview-deleted-moved = {
    $count ->
        [one] Espaço { $removed } removido, { $count } janela movida para { $target }
       *[other] Espaço { $removed } removido, { $count } janelas movidas para { $target }
}
comp-overview-renamed = Espaço { $index } renomeado para “{ $name }”
comp-overview-name-cleared = Nome do espaço { $index } limpo
