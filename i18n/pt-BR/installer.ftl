# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = Aplicativo local · { $kind }
installer-phase-metadata = Lendo informações do aplicativo
installer-phase-register = Registrando aplicativo
installer-progress-copied = { $percent }% copiado · Instalando para sua conta

installer-checking-title = Verificando arquivo
installer-checking-description = Lendo o tipo e o tamanho do arquivo. O aplicativo não será executado.
installer-checking-status = Lendo arquivo local
installer-checking-detail = Você poderá confirmar a instalação após a verificação.
installer-checking-secondary = Cancelar
installer-checking-primary = Verificando

installer-confirm-title = Instalar este aplicativo?
installer-confirm-description = Instale apenas aplicativos de fontes confiáveis. A instalação não inicia o aplicativo.
installer-confirm-status = Instalar para sua conta
installer-confirm-detail = O aplicativo ficará no inicializador. A rede e os arquivos seguem as permissões do sistema.
installer-confirm-secondary = Cancelar
installer-confirm-primary = Instalar

installer-replace-title = Substituir aplicativo?
installer-replace-description = Já existe um aplicativo com este nome de arquivo. Se houver falha, a versão atual será mantida.
installer-replace-status = Substituir só este aplicativo
installer-replace-detail = Outros aplicativos e o arquivo original permanecem inalterados.
installer-replace-secondary = Cancelar
installer-replace-primary = Substituir

installer-installing-title = Instalando aplicativo
installer-installing-description = Preparando uma cópia local. Mantenha esta janela aberta.
installer-installing-status = Copiando arquivo do aplicativo
installer-installing-secondary = Cancelar
installer-installing-primary = Instalando

installer-success-title = Instalação concluída
installer-success-description = O aplicativo está no inicializador. O arquivo original não foi alterado.
installer-success-status = Pronto para abrir
installer-success-detail = O aplicativo seguirá as permissões do sistema.
installer-success-secondary = Fechar
installer-success-primary = Abrir aplicativo

installer-error-title = Falha na instalação
installer-error-description = Não foi possível concluir. A versão anterior não foi alterada.
installer-error-status = Verifique o arquivo e tente novamente
installer-error-detail = Arquivo inválido ou ilegível, ou sem permissão para gravar na pasta de instalação.
installer-error-secondary = Fechar
installer-error-primary = Tentar novamente

installer-cancel-confirm-title = Cancelar instalação?
installer-cancel-confirm-description = Esta instalação será interrompida. A versão instalada será mantida.
installer-cancel-confirm-status = Instalação pausada
installer-cancel-confirm-detail = Continue a instalação ou cancele e remova os arquivos temporários.
installer-cancel-confirm-secondary = Continuar
installer-cancel-confirm-primary = Cancelar instalação

installer-cancelled-title = Instalação cancelada
installer-cancelled-description = Os arquivos temporários foram removidos. A versão anterior não foi alterada.
installer-cancelled-status = Nenhum novo aplicativo instalado
installer-cancelled-detail = Tente novamente ou feche esta janela.
installer-cancelled-secondary = Fechar
installer-cancelled-primary = Tentar novamente

installer-flatpak-title = Instalador de aplicativos
installer-flatpak-runtime = Ambiente de execução
installer-flatpak-permissions = Permissões solicitadas
installer-flatpak-unknown = O pacote remoto define as permissões.
installer-flatpak-none = A prévia não lista permissões.
installer-flatpak-replace = Este ramo já está instalado. Confirme para atualizá-lo.
installer-flatpak-installing = Instalando o Flatpak e o ambiente de execução necessário.
installer-flatpak-resolve = Resolvendo dependências
installer-flatpak-download = Baixando
installer-flatpak-deploy = Implantando
installer-flatpak-scope = Instalar para sua conta
installer-flatpak-cancel-description = A implantação pode estar em andamento. Confirme para pedir a interrupção.
installer-flatpak-cancel-detail = As dependências já instaladas podem permanecer.
installer-flatpak-cancel-status = Cancelar a instalação
installer-flatpak-cancelled = O Flatpak interrompeu a instalação.
installer-flatpak-cancelled-status = Instalação interrompida
installer-flatpak-cancelled-detail = Tente novamente ou feche esta janela.
installer-flatpak-failed = O Flatpak não concluiu a instalação.
installer-flatpak-error = Confira os detalhes e tente novamente
installer-flatpak-error-detail = Não foi possível instalar o pacote selecionado.
installer-flatpak-runtime-success = O ambiente de execução foi instalado.
installer-perm-network = Acesso à rede
installer-perm-home = Acesso completo à pasta pessoal
installer-perm-wayland = Tela Wayland

installer-blocked-title = Não foi possível instalar
installer-blocked-description = Verifique a compatibilidade do pacote e o espaço disponível.
installer-blocked-status = Resolva estes problemas antes de instalar
installer-blocked-architecture = Arquitetura incompatível. Pacote: { $pkg }. Sistema: { $host }.
installer-blocked-damaged = Pacote incompleto ou danificado. Baixe-o novamente.
installer-blocked-space = Espaço insuficiente. Libere espaço e tente novamente.
