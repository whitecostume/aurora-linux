# shell strings — pt-BR

category-all = Todos
category-frequent = Frequentes
category-productivity = Trabalho
category-creative = Criativo
category-system = Sistema
source-apps = Apps
source-settings = Configurações
source-files = Arquivos
not-connected = Não conectado
brightness = Brilho
volume = Volume
muted = Mudo
wifi-offline = Offline · sem rede
connected = { $arg0 } · conectado
fullscreen = Tela cheia
exit-fullscreen = Sair da tela cheia
dock-settings = Configurações
dock-trash = Lixeira
dock-launcher = Iniciador · Ctrl K
app-menu-open = Abrir
app-menu-force-close = Forçar fechamento
app-menu-remove = Desinstalar…
app-menu-develop = Abrir no modo desenvolvedor
app-menu-pin = Fixar no Dock
app-menu-unpin = Desafixar do Dock
app-menu-quit = Sair
dock-background-running = { $arg0 } · Em segundo plano
launcher-title = Aplicativos
launcher-search = Pesquisar apps, arquivos, configurações ou perguntar à Aurora AI…
launcher-recent = Recentes
launcher-recent-note = Últimos 7 dias
launcher-all-apps = Todos os apps
launcher-app-count = {
    $count ->
        [one] { $count } app
       *[other] { $count } apps
}
launcher-hint-grid = ↑↓ selecionar · Enter abrir · digitar para buscar
launcher-hint-search = ↑↓ selecionar · Enter abrir · Esc fechar
launcher-more-results = {
    $count ->
        [one] mais { $count }
       *[other] mais { $count }
}
launcher-sources = Apps · Configurações · Arquivos
launcher-natural = Apps, arquivos, configurações e linguagem natural
launcher-close = Fechar
launcher-ask-ai = Perguntar à Aurora AI
launcher-ask-ai-query = Entregar “{ $arg0 }” à Aurora AI
launcher-ai-preview = A IA pré-visualiza cada ação antes de confirmar
clipboard-title = Histórico da área de transferência
clipboard-note = Últimos 7 dias · somente este dispositivo
clipboard-clear = Limpar
clipboard-empty = A área de transferência está vazia
clipboard-privacy = O conteúdo não é enviado à nuvem; a IA pede permissão separada.
clipboard-copying = Copiando…
clipboard-copy-failed = Não foi possível copiar. Tente novamente.
clipboard-unavailable = A área de transferência está indisponível.
clipboard-copied = Copiado
clipboard-enable = Ativar histórico
clipboard-disable = Desativar e limpar
clipboard-off = O histórico está desativado. Ative-o para salvar novas cópias.
clip-image = Imagem
clip-text = Texto
clip-link = Link
clip-command = Comando
clip-path = Caminho
calendar-open = Abrir calendário →
drawer-title = Centro Aurora
drawer-subtitle = Local + nuvem · ações com confirmação
drawer-notifications = Notificações
drawer-quick = Configurações rápidas
drawer-connections = Conexões
drawer-stable = Estável
no-bluetooth-device = Nenhum dispositivo conectado
ai-greeting = Olá, aurora
ai-question = O que devo fazer?
ai-placeholder = Descreva uma tarefa ou segure Espaço para falar
ai-preview-note = Cada ação é pré-visualizada e só roda após seu consentimento
ai-error-heading = Falha na execução
ai-running = Em execução · { $arg0 }
ai-steps-done = { $arg0 } de { $arg1 } etapas · { $arg2 }
ai-recent = Recente por IA
ai-empty = Nenhuma ação da IA ainda
ai-context = Contexto
ai-desktop = Área de trabalho
ai-no-focused-window = Nenhuma janela em foco
ai-show-history = Mostrar histórico completo
ai-hide-history = Ocultar histórico completo
ai-move-count = { $arg0 } de { $arg1 } arquivos movidos
ai-moving = Movendo { $arg0 }
ai-renaming = Renomeando { $arg0 }
ai-undo = Desfazer
ai-run-background = Em segundo plano
ai-modal-scope-files = Estes itens só são movidos ou renomeados nas pastas que aprovares; cada etapa é registada na auditoria.
ai-undo-completed = Desfeito · { $arg0 }
notifications-dnd = Não perturbe
notifications-dnd-detail = Silencia alertas e mantém no centro
notifications-settings = Configurações de notificação
notifications-clear-all = Limpar tudo
notifications-empty = Nenhuma notificação
notifications-empty-detail = As novas notificações aparecem aqui.
notifications-count = {
    $count ->
        [one] { $count } item
       *[other] { $count } itens
}
notifications-earlier = Anteriores
notifications-unread = { $arg0 } não lidas
notifications-mark-read = Marcar todas como lidas
quick-bluetooth = Bluetooth
quick-dnd = Não perturbe
quick-media-empty = Nenhuma mídia tocando
quick-dark = Escuro
quick-cast = Transmitir
quick-power-saving = Economia de energia
quick-all-settings = Todas as configurações
quick-lock = Bloquear
ai-service-unavailable = Serviço de IA indisponível
ai-history-read-failed = Não foi possível ler o histórico da IA
ai-not-running = O serviço de IA não está em execução
ai-plan-failed = Não foi possível solicitar um plano de IA
ai-disconnected = Serviço de IA desconectado
ai-approval-failed = Não foi possível abrir a confirmação
ai-exec-failed = Não foi possível executar o plano
ai-preparing = Preparando
ai-completed = Concluído · { $arg0 }
ai-executing = Em execução
ai-modal-title = Aurora AI quer executar uma ação
ai-modal-subtitle = Precisa da sua confirmação · pode cancelar a qualquer momento
ai-modal-scope = Afeta apenas o seu App Space; cada etapa é registrada na auditoria.
ai-allow = Permitir e executar
ai-cancel = Cancelar

# L3 session menu and crash dialog labels
session-lock = Bloquear tela
session-settings = Configurações
session-overview = Visão geral das janelas
session-account-local = Conta local
session-hint-power-off = Segundos até desligar · Você pode cancelar
session-hint-restart = Segundos até reiniciar · Você pode cancelar
session-warning-unsaved = Documentos não salvos podem ser perdidos.
session-power-now = Desligar agora
crash-title = O app fechou inesperadamente
crash-ok = OK
crash-stack-show = Mostrar pilha
crash-stack-hide = Ocultar pilha
crash-stack-select-all = Selecionar tudo
crash-stack-copy = Copiar
crash-stack-empty = Nenhum rastreamento de pilha disponível.

launch-title = Falha ao iniciar
launch-close = Fechar
launch-remove = Desinstalar
launch-execution = Verifique as permissões ou reinstale o aplicativo.
launch-confirm = Desinstalar aplicativo?
launch-description = O arquivo baixado será mantido.
launch-cancel = Cancelar
launch-architecture = Arquitetura incompatível. Pacote: { $pkg }. Sistema: { $host }.
launch-damaged = Pacote incompleto ou danificado. Baixe-o novamente.
launch-space = Espaço insuficiente. Libere espaço e tente novamente.

dock-unpin = Desafixar
dock-show-all = Mostrar todas as janelas
dock-new-window = Nova janela
dock-quit-all = Sair de todos
dock-unavailable = Prévia indisponível
dock-minimized = Minimizada
dock-workspace = Área { $arg0 }
dock-empty = Nenhuma janela aberta

desktop-new = Nova pasta
desktop-terminal = Abrir terminal aqui
desktop-tidy = Organizar
desktop-sort = Ordenar por
desktop-snap = Alinhar à grade
desktop-left = Alinhar à esquerda
desktop-right = Alinhar à direita
desktop-wallpaper = Alterar papel de parede…
desktop-set-wallpaper = Definir como papel de parede
desktop-wallpaper-error = Falha na importação. Confira o formato e as dimensões.
desktop-name = Nome
desktop-type = Tipo
desktop-modified = Data de modificação
desktop-size = Tamanho
desktop-open = Abrir
desktop-with = Abrir com…
desktop-rename = Renomear
desktop-copy = Copiar
desktop-reveal = Mostrar em Arquivos
desktop-trash = Mover para a lixeira
desktop-permanent = Excluir a seleção permanentemente?
desktop-warning = Os itens não irão para a lixeira e não poderão ser recuperados.
desktop-delete = Excluir
desktop-failed = Falha na operação. Confira o nome e as permissões.
# B20 workspace ribbon menu & inline rename
workspace-menu-rename = Renomear espaço…
workspace-menu-add = Novo espaço
workspace-menu-delete = Excluir espaço
workspace-menu-move-hint = Janelas→{ $target }
workspace-rename-title = Renomear espaço { $index }
workspace-rename-clear-hint = Vazio para número
workspace-rename-placeholder = Espaço { $index }
workspace-rename-save = Salvar
workspace-rename-cancel = Cancelar
