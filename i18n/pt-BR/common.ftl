# Shared terms and common labels — Brazilian Portuguese (pt-BR)

-brand-name = Aurora
-term-dnd = Não perturbe
-term-workspace = Área de trabalho

common-ok = OK
common-cancel = Cancelar
common-close = Fechar
common-ai-confirm = Permitir e executar
common-dnd = { -term-dnd }
common-workspace-title = { -term-workspace } { $index }
common-app-count = { $count ->
    [one] { $count } aplicativo
   *[other] { $count } aplicativos
}

# ---- L2 shared catalogue ----

common-error-line = { $prefix }: { $error }
group-personal = APARÊNCIA
group-system = HARDWARE
group-connection = REDE E ENTRADA
group-security = APPS E SEGURANÇA
group-about = SISTEMA
page-appearance-label = Aparência e papel de parede
    .keywords = tema escuro claro destaque animações
page-wallpaper-label = Papel de parede
    .keywords = plano de fundo imagem
page-lock-label = Bloqueio e contas
    .keywords = desbloquear senha tela
page-display-label = Tela
    .keywords = resolução escala tela monitor
page-pointer-label = Teclado e mouse
    .keywords = mouse touchpad velocidade cursor
page-sound-label = Som
    .keywords = áudio volume saída alto-falante
page-power-label = Energia
    .keywords = suspender bateria energia
page-updates-label = Atualizações
    .keywords = atualização sistema software
page-network-label = Rede
    .keywords = wifi wi-fi internet rede
page-bluetooth-label = Bluetooth e dispositivos
    .keywords = fone emparelhar sem fio
page-permissions-label = Apps e permissões
    .keywords = sandbox segurança privacidade
page-defaults-label = Aplicativos padrão
    .keywords = abrir com arquivos padrão
page-about-label = Sobre e atualizações
    .keywords = versão informações hardware
page-language-label = Idioma e entrada
    .keywords = idioma região localidade português
ime-unavailable = O método de entrada não responde. A entrada direta foi ativada.
today = Hoje
on = Ativado
off = Desativado
switcher-cancel = Cancelar
ai-suggestion-archive = Organizar downloads
    .chip = Organizar downloads
ai-suggestion-display = Segunda tela
    .chip = Segunda tela
ai-suggestion-screenshot = Captura de tela
    .chip = Captura de tela
ai-suggestion-summarize = Resumir pasta
    .chip = Resumir pasta
ai-suggestion-duplicates = Encontrar duplicatas
    .chip = Encontrar duplicatas
ai-suggestion-organize = Organizar por tipo
    .chip = Organizar por tipo
locked = Bloqueado
lock-no-player = Nenhum player ativo
page-drivers-label = Drivers
    .keywords = vídeo placa gráfica GPU NVIDIA AMD Intel
page-startup-label = Aplicativos de inicialização
    .keywords = inicialização automática login
page-storage-label = Armazenamento
    .keywords = disco capacidade espaço unidade
page-printers-label = Impressoras
    .keywords = imprimir impressora IPP CUPS
page-accounts-label = Contas
    .keywords = usuário senha login administrador
page-accessibility-label = Acessibilidade
    .keywords = contraste tamanho do texto teclado acessibilidade
calendar-empty = Nenhum evento neste dia
files-column-name = Nome
files-column-size = Tamanho
files-open = Abrir
files-open-folder = Abrir pasta
files-cancel = Cancelar

# ---- L4 date & relative-time templates ----

date-weekday-short-1 = seg
date-weekday-short-2 = ter
date-weekday-short-3 = qua
date-weekday-short-4 = qui
date-weekday-short-5 = sex
date-weekday-short-6 = sáb.
date-weekday-short-7 = dom
date-weekday-long-1 = segunda-feira
date-weekday-long-2 = terça-feira
date-weekday-long-3 = quarta-feira
date-weekday-long-4 = quinta-feira
date-weekday-long-5 = sexta-feira
date-weekday-long-6 = sábado
date-weekday-long-7 = domingo
date-weekday-lock-1 = segunda-feira
date-weekday-lock-2 = terça-feira
date-weekday-lock-3 = quarta-feira
date-weekday-lock-4 = quinta-feira
date-weekday-lock-5 = sexta-feira
date-weekday-lock-6 = sábado
date-weekday-lock-7 = domingo
date-month-1 = janeiro
date-month-2 = fevereiro
date-month-3 = março
date-month-4 = abril
date-month-5 = maio
date-month-6 = junho
date-month-7 = julho
date-month-8 = agosto
date-month-9 = setembro
date-month-10 = outubro
date-month-11 = novembro
date-month-12 = dezembro
date-month-short-1 = jan.
date-month-short-2 = fev.
date-month-short-3 = mar.
date-month-short-4 = abr.
date-month-short-5 = mai.
date-month-short-6 = jun.
date-month-short-7 = jul.
date-month-short-8 = ago.
date-month-short-9 = set.
date-month-short-10 = out.
date-month-short-11 = nov.
date-month-short-12 = dez.
date-month-genitive-1 = janeiro
date-month-genitive-2 = fevereiro
date-month-genitive-3 = março
date-month-genitive-4 = abril
date-month-genitive-5 = maio
date-month-genitive-6 = junho
date-month-genitive-7 = julho
date-month-genitive-8 = agosto
date-month-genitive-9 = setembro
date-month-genitive-10 = outubro
date-month-genitive-11 = novembro
date-month-genitive-12 = dezembro
date-month-lock-1 = janeiro
date-month-lock-2 = fevereiro
date-month-lock-3 = março
date-month-lock-4 = abril
date-month-lock-5 = maio
date-month-lock-6 = junho
date-month-lock-7 = julho
date-month-lock-8 = agosto
date-month-lock-9 = setembro
date-month-lock-10 = outubro
date-month-lock-11 = novembro
date-month-lock-12 = dezembro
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
date-ribbon = { $weekday_short }, { $day } de { $month_short }
date-month-year = { $month_name } de { $year }
date-greeter = { $weekday_lock }, { $day } de { $month_lock }
date-greeter-locked = { $date } · { $locked }
date-lock = { $weekday_lock }, { $day } de { $month_lock } de { $year } · { $locked }
date-today = Hoje: { $day } de { $month_genitive }
date-short = { $day }/{ $month }/{ $year }
date-relative-just-now = agora mesmo
date-relative-minutes = { $count ->
    [one] há { $count } min
   *[other] há { $count } min
}
date-relative-hours = { $count ->
    [one] há { $count } h
   *[other] há { $count } h
}
date-relative-days = { $count ->
    [one] há 1 dia
   *[other] há { $count } dias
}

# L3 shared narrow weekdays and power action labels
date-weekday-narrow-mon = Seg
date-weekday-narrow-tue = Ter
date-weekday-narrow-wed = Qua
date-weekday-narrow-thu = Qui
date-weekday-narrow-fri = Sex
date-weekday-narrow-sat = Sáb
date-weekday-narrow-sun = Dom
power-sleep = Suspender
power-restart = Reiniciar
power-off = Desligar
power-confirm-off = Desligar?
power-confirm-restart = Reiniciar?
power-action-failed = Falha na ação de energia

# L3 shared category, default app, audio, clipboard, file-kind, and search labels
cat-all = Todos
cat-frequent = Frequentes
cat-productivity = Produtividade
cat-creative = Criação
cat-system = Sistema
default-app-none = Nenhum app
default-app-first-match = { $name } (primeira correspondência)
audio-muted = Mudo
clip-kind-text = Texto
clip-kind-link = Link
clip-kind-command = Comando
clip-kind-path = Caminho
clip-kind-image = Imagem
file-kind-folder = Pasta
file-kind-text = Texto
file-kind-extension = Arquivo { $ext }
search-source-app = Apps
search-source-setting = Configurações
search-source-file = Arquivos
search-recent-parent = Recentes · { $parent }

page-input-method-label = Método de entrada
    .keywords = entrada pinyin shuangpin dicionário fcitx5
page-keyboard-label = Teclado

# UF22 Round 6 · Flagship Chinese IME
ime-menu-pin = Fixar candidato
ime-menu-add-phrase = Adicionar frase personalizada
ime-menu-delete = Excluir entrada
ime-cloud-tag = Nuvem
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
ime-mode-cloud = Nuvem
ime-mode-safe = Seguro
ime-mode-english = Inglês
