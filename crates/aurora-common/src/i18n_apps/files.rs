//! Files app strings.
//!
//! Owned by the Files migration: edit only this file, not [`crate::i18n`] and
//! not another app's module. Row order is the one in [`crate::i18n::Language`]:
//! zh-Hans, en, ja, it, de, fr, es, ru, pt-BR.
//!
//! Add a variant to `Key` with its nine strings and the generated `text`,
//! `t`, `one`, `two` and `three` become available to the app:
//!
//! ```ignore
//! use aurora_common::i18n_apps::files;
//! title.set_text(files::t(files::Key::WindowTitle));
//! footer.set_text(files::two(files::Key::MovedItems, count, folder));
//! ```
//!
//! The Chinese rows are the strings the design's file-manager window uses
//! (`prototype.html` `.files-side`, `.files-toolbar`, `.files-head`,
//! `.files-status`). The status and trash counts are templates because the
//! number, the selection and the free-space value are formatted at paint time;
//! the file manager never concatenates a half sentence.

use super::catalogue;

catalogue! {
    /// A Files string, resolved through the shared pseudo-locale flag.
    pub enum Key {
        CompressZip => ("压缩为 ZIP…", "Compress to ZIP…", "ZIP に圧縮…", "Comprimi in ZIP…", "Als ZIP komprimieren…", "Compresser en ZIP…", "Comprimir en ZIP…", "Сжать в ZIP…", "Compactar em ZIP…"),
        ExtractHere => ("解压到此处", "Extract here", "ここに展開", "Estrai qui", "Hier entpacken", "Extraire ici", "Extraer aquí", "Распаковать здесь", "Extrair aqui"),
        ArchiveName => ("压缩包名称", "Archive name", "アーカイブ名", "Nome archivio", "Archivname", "Nom de l’archive", "Nombre del archivo", "Имя архива", "Nome do arquivo"),
        ArchiveDefault => ("归档.zip", "Archive.zip", "アーカイブ.zip", "Archivio.zip", "Archiv.zip", "Archive.zip", "Archivo.zip", "Архив.zip", "Arquivo.zip"),
        Compress => ("压缩", "Compress", "圧縮", "Comprimi", "Komprimieren", "Compresser", "Comprimir", "Сжать", "Compactar"),
        Compressing => ("正在压缩", "Compressing", "圧縮中", "Compressione", "Wird komprimiert", "Compression", "Comprimiendo", "Сжатие", "Compactando"),
        Extracting => ("正在解压", "Extracting", "展開中", "Estrazione", "Wird entpackt", "Extraction", "Extrayendo", "Распаковка", "Extraindo"),
        PlaceDevices => ("移动设备", "Removable devices", "リムーバブル機器", "Dispositivi rimovibili", "Wechselmedien", "Supports amovibles", "Dispositivos extraíbles", "Съёмные устройства", "Dispositivos removíveis"),
        DevicesEmpty => ("没有可用的移动设备。", "No removable devices available.", "リムーバブル機器がありません。", "Nessun dispositivo rimovibile disponibile.", "Keine Wechselmedien verfügbar.", "Aucun support amovible disponible.", "No hay dispositivos extraíbles disponibles.", "Нет доступных съёмных устройств.", "Nenhum dispositivo removível disponível."),
        PlaceNetwork => ("连接网络共享", "Connect to a share", "共有に接続", "Connetti a una condivisione", "Mit Freigabe verbinden", "Connexion à un partage", "Conectar a un recurso", "Подключиться к ресурсу", "Conectar a um compartilhamento"),
        ShareAddress => ("共享地址", "Share address", "共有アドレス", "Indirizzo condivisione", "Freigabeadresse", "Adresse du partage", "Dirección del recurso", "Адрес ресурса", "Endereço do compartilhamento"),
        ShareInvalid => ("请输入有效的 SMB 或 SFTP 地址。", "Enter a valid SMB or SFTP address.", "有効な SMB または SFTP アドレスを入力してください。", "Inserisci un indirizzo SMB o SFTP valido.", "Gib eine gültige SMB- oder SFTP-Adresse ein.", "Saisissez une adresse SMB ou SFTP valide.", "Introduce una dirección SMB o SFTP válida.", "Введите допустимый адрес SMB или SFTP.", "Digite um endereço SMB ou SFTP válido."),
        ShareAuth => ("共享身份验证", "Share authentication", "共有の認証", "Autenticazione", "Freigabeanmeldung", "Authentification", "Autenticación", "Вход в ресурс", "Autenticação"),
        ShareUser => ("用户名", "Username", "ユーザー名", "Nome utente", "Benutzername", "Identifiant", "Usuario", "Имя пользователя", "Usuário"),
        ShareDomain => ("域（可选）", "Domain (optional)", "ドメイン（任意）", "Dominio (opzionale)", "Domäne (optional)", "Domaine (facultatif)", "Dominio (opcional)", "Домен (необязательно)", "Domínio (opcional)"),
        SharePassword => ("密码", "Password", "パスワード", "Password", "Passwort", "Mot de passe", "Contraseña", "Пароль", "Senha"),
        ShareConnect => ("连接", "Connect", "接続", "Connetti", "Verbinden", "Connexion", "Conectar", "Подключить", "Conectar"),
        ShareDisconnect => ("断开", "Disconnect", "切断", "Disconnetti", "Trennen", "Déconnecter", "Desconectar", "Отключить", "Desconectar"),
        ShareConnecting => ("正在连接", "Connecting", "接続中", "Connessione", "Wird verbunden", "Connexion en cours", "Conectando", "Подключение", "Conectando"),
        DeviceMount => ("挂载", "Mount", "マウント", "Monta", "Einhängen", "Monter", "Montar", "Подключить", "Montar"),
        DeviceUnmount => ("卸载", "Unmount", "取り外す", "Smonta", "Aushängen", "Démonter", "Desmontar", "Отключить", "Desmontar"),
        DeviceMounting => ("正在挂载", "Mounting", "マウント中", "Montaggio", "Wird eingehängt", "Montage", "Montando", "Подключение", "Montando"),
        DeviceUnmounting => ("正在卸载", "Unmounting", "取り外し中", "Smontaggio", "Wird ausgehängt", "Démontage", "Desmontando", "Отключение", "Desmontando"),
        StorageDone => ("操作完成", "Operation complete", "操作が完了しました", "Operazione completata", "Vorgang abgeschlossen", "Opération terminée", "Operación completada", "Операция завершена", "Operação concluída"),
        StorageFailed => ("操作失败", "Operation failed", "操作に失敗しました", "Operazione non riuscita", "Vorgang fehlgeschlagen", "Échec de l’opération", "No se pudo completar", "Ошибка операции", "Falha na operação"),
        StorageLocalPath => ("挂载位置不可访问。", "The mount location is unavailable.", "マウント先にアクセスできません。", "Il punto di montaggio non è disponibile.", "Der Einhängepunkt ist nicht erreichbar.", "Le point de montage est indisponible.", "La ubicación de montaje no está disponible.", "Точка монтирования недоступна.", "O local de montagem está indisponível."),
        StorageClose => ("关闭", "Close", "閉じる", "Chiudi", "Schließen", "Fermer", "Cerrar", "Закрыть", "Fechar"),
        // ---- window and sidebar ------------------------------------------
        /// The app's own name, also the window title before a folder loads.
        AppName => (
            "文件", "Files", "ファイル", "File", "Dateien",
            "Fichiers", "Archivos", "Файлы", "Arquivos",
        ),
        /// `AppName` and the current folder (or the trash), separated by the
        /// design's em dash.
        WindowTitle => (
            "{} — {}", "{} — {}", "{} — {}", "{} — {}", "{} — {}",
            "{} — {}", "{} — {}", "{} — {}", "{} — {}",
        ),
        GroupFavorites => (
            "收藏", "Favorites", "お気に入り", "Preferiti", "Favoriten",
            "Favoris", "Favoritos", "Избранное", "Favoritos",
        ),
        GroupLocations => (
            "位置", "Locations", "場所", "Posizioni", "Orte",
            "Emplacements", "Ubicaciones", "Места", "Locais",
        ),
        GroupOther => (
            "其他", "Other", "その他", "Altro", "Sonstiges",
            "Autre", "Otro", "Другое", "Outros",
        ),
        PlaceHome => (
            "主目录", "Home", "ホーム", "Home", "Persönlicher Ordner",
            "Dossier personnel", "Carpeta personal", "Домашняя папка",
            "Pasta pessoal",
        ),
        PlaceRecent => (
            "最近", "Recent", "最近", "Recenti", "Zuletzt",
            "Récents", "Recientes", "Недавние", "Recentes",
        ),
        PlaceStarred => (
            "星标", "Starred", "スター", "Speciali", "Markiert",
            "Étoilés", "Destacados", "Помеченные", "Com estrela",
        ),
        EmptyRecentHeading => (
            "暂无最近文件", "No recent files", "最近使ったファイルはありません", "Nessun file recente", "Keine zuletzt geöffneten Dateien",
            "Aucun fichier récent", "No hay archivos recientes", "Нет недавних файлов", "Nenhum arquivo recente",
        ),
        EmptyRecentBody => (
            "打开的文件会显示在这里。", "Files you open will appear here.", "開いたファイルはここに表示されます。", "I file che apri appariranno qui.", "Geöffnete Dateien werden hier angezeigt.",
            "Les fichiers que vous ouvrez apparaissent ici.", "Los archivos que abras aparecerán aquí.", "Здесь появятся открытые вами файлы.", "Os arquivos que você abrir aparecerão aqui.",
        ),
        EmptyStarredHeading => (
            "暂无星标项目", "No starred items", "スター付きの項目はありません", "Nessun elemento speciale", "Keine markierten Elemente",
            "Aucun élément étoilé", "No hay elementos destacados", "Нет помеченных элементов", "Nenhum item com estrela",
        ),
        EmptyStarredBody => (
            "右键点击文件或文件夹，选择「添加星标」。", "Right-click a file or folder and choose Add star.", "ファイルやフォルダーを右クリックして「スターを付ける」を選びます。", "Fai clic destro su un file o una cartella e scegli Aggiungi stella.", "Klicke mit der rechten Maustaste auf eine Datei oder einen Ordner und wähle Markieren.",
            "Faites un clic droit sur un fichier ou un dossier, puis choisissez Ajouter une étoile.", "Haz clic derecho en un archivo o carpeta y elige Destacar.", "Щёлкните файл или папку правой кнопкой мыши и выберите «Пометить».", "Clique com o botão direito em um arquivo ou pasta e escolha Adicionar estrela.",
        ),
        AddStar => (
            "添加星标", "Add star", "スターを付ける", "Aggiungi stella", "Markieren",
            "Ajouter une étoile", "Destacar", "Пометить", "Adicionar estrela",
        ),
        RemoveStar => (
            "取消星标", "Remove star", "スターを外す", "Rimuovi stella", "Markierung entfernen",
            "Retirer l’étoile", "Quitar destacado", "Снять пометку", "Remover estrela",
        ),
        StarError => (
            "无法保存星标：{}", "Could not save the star: {}", "スターを保存できません: {}", "Impossibile salvare la stella: {}", "Markierung konnte nicht gespeichert werden: {}",
            "Impossible d’enregistrer l’étoile : {}", "No se pudo guardar el destacado: {}", "Не удалось сохранить пометку: {}", "Não foi possível salvar a estrela: {}",
        ),
        PlaceDownloads => (
            "下载", "Downloads", "ダウンロード", "Scaricati", "Downloads",
            "Téléchargements", "Descargas", "Загрузки", "Downloads",
        ),
        PlacePictures => (
            "图片", "Pictures", "ピクチャ", "Immagini", "Bilder",
            "Images", "Imágenes", "Изображения", "Imagens",
        ),
        PlaceDocuments => (
            "文稿", "Documents", "書類", "Documenti", "Dokumente",
            "Documents", "Documentos", "Документы", "Documentos",
        ),
        PlaceTrash => (
            "废纸篓", "Trash", "ゴミ箱", "Cestino", "Papierkorb",
            "Corbeille", "Papelera", "Корзина", "Lixeira",
        ),

        // ---- toolbar and columns -----------------------------------------
        ToolbarNew => (
            "新建", "New", "新規", "Nuovo", "Neu",
            "Nouveau", "Nuevo", "Создать", "Novo",
        ),
        ColumnName => (
            "名称", "Name", "名前", "Nome", "Name",
            "Nom", "Nombre", "Имя", "Nome",
        ),
        ColumnSize => (
            "大小", "Size", "サイズ", "Dimensione", "Größe",
            "Taille", "Tamaño", "Размер", "Tamanho",
        ),
        ColumnModified => (
            "修改时间", "Modified", "更新日時", "Modificato", "Geändert",
            "Modifié", "Modificado", "Изменено", "Modificado",
        ),
        /// The trash view's date column: the parked item's deletion date, not
        /// its modification time.
        ColumnDeleted => (
            "删除日期", "Deleted", "削除日時", "Eliminato", "Gelöscht",
            "Supprimé", "Eliminado", "Удалено", "Excluído",
        ),
        ColumnType => (
            "类型", "Type", "種類", "Tipo", "Typ",
            "Type", "Tipo", "Тип", "Tipo",
        ),
        /// A sorted column header; the arrow is part of the translated row so
        /// the caller never concatenates glyphs onto a label.
        SortAscending => (
            "{} ↑", "{} ↑", "{} ↑", "{} ↑", "{} ↑",
            "{} ↑", "{} ↑", "{} ↑", "{} ↑",
        ),
        SortDescending => (
            "{} ↓", "{} ↓", "{} ↓", "{} ↓", "{} ↓",
            "{} ↓", "{} ↓", "{} ↓", "{} ↓",
        ),

        // ---- context menu ------------------------------------------------
        Open => (
            "打开", "Open", "開く", "Apri", "Öffnen",
            "Ouvrir", "Abrir", "Открыть", "Abrir",
        ),
        OpenFolder => ("打开文件夹", "Open Folder", "フォルダーを開く", "Apri cartella", "Ordner öffnen", "Ouvrir le dossier", "Abrir carpeta", "Открыть папку", "Abrir pasta"),
        PickerOpen => ("打开文件", "Open File", "ファイルを開く", "Apri file", "Datei öffnen", "Ouvrir un fichier", "Abrir archivo", "Открыть файл", "Abrir arquivo"),
        PickerSave => ("保存文件", "Save File", "ファイルを保存", "Salva file", "Datei speichern", "Enregistrer le fichier", "Guardar archivo", "Сохранить файл", "Salvar arquivo"),
        PickerSaveAction => ("保存", "Save", "保存", "Salva", "Speichern", "Enregistrer", "Guardar", "Сохранить", "Salvar"),
        PickerSelect => ("选择", "Select", "選択", "Seleziona", "Auswählen", "Sélectionner", "Seleccionar", "Выбрать", "Selecionar"),
        PickerFileName => ("文件名", "File name", "ファイル名", "Nome file", "Dateiname", "Nom du fichier", "Nombre del archivo", "Имя файла", "Nome do arquivo"),
        PickerEmpty => ("此文件夹为空", "This folder is empty", "このフォルダーは空です", "Questa cartella è vuota", "Dieser Ordner ist leer", "Ce dossier est vide", "Esta carpeta está vacía", "Эта папка пуста", "Esta pasta está vazia"),
        FontInstaller => ("字体安装器", "Font Installer", "フォントインストーラー", "Installa caratteri", "Schriftinstallation", "Installation de polices", "Instalador de fuentes", "Установка шрифтов", "Instalador de fontes"),
        FontInstall => ("安装", "Install", "インストール", "Installa", "Installieren", "Installer", "Instalar", "Установить", "Instalar"),
        FontClose => ("关闭", "Close", "閉じる", "Chiudi", "Schließen", "Fermer", "Cerrar", "Закрыть", "Fechar"),
        FontInvalid => ("无法读取字体", "Unable to read font", "フォントを読み込めません", "Impossibile leggere il carattere", "Schrift kann nicht gelesen werden", "Impossible de lire la police", "No se puede leer la fuente", "Не удалось прочитать шрифт", "Não foi possível ler a fonte"),
        FontInvalidPreview => ("此文件无法作为 TrueType 字体打开。", "This file could not be opened as a TrueType font.", "このファイルを TrueType フォントとして開けません。", "Impossibile aprire il file come carattere TrueType.", "Die Datei konnte nicht als TrueType-Schrift geöffnet werden.", "Impossible d’ouvrir ce fichier comme police TrueType.", "No se puede abrir el archivo como fuente TrueType.", "Не удалось открыть файл как шрифт TrueType.", "Não foi possível abrir o arquivo como fonte TrueType."),
        FontReady => ("为当前账户安装字体。已打开的应用可能需要重启。", "Install for this account. Reopen apps to refresh their font lists.", "現在のアカウントにインストールします。アプリの再起動が必要な場合があります。", "Installa per questo account. Riapri le app per aggiornare l’elenco dei caratteri.", "Für dieses Konto installieren. Apps bei Bedarf neu starten.", "Installe la police pour ce compte. Rouvrez les applications si nécessaire.", "Instala para esta cuenta. Vuelve a abrir las aplicaciones si es necesario.", "Установка для этой учётной записи. При необходимости перезапустите приложения.", "Instale para esta conta. Reabra os aplicativos para atualizar a lista de fontes."),
        FontInstalled => ("字体已安装到当前账户。", "The font is installed for this account.", "現在のアカウントにフォントをインストールしました。", "Carattere installato per questo account.", "Die Schrift wurde für dieses Konto installiert.", "La police a été installée pour ce compte.", "La fuente se instaló para esta cuenta.", "Шрифт установлен для этой учётной записи.", "A fonte foi instalada para esta conta."),
        FontChooseValid => ("请选择有效的 .ttf 文件。", "Choose a valid .ttf file.", "有効な .ttf ファイルを選択してください。", "Seleziona un file .ttf valido.", "Wähle eine gültige .ttf-Datei aus.", "Choisissez un fichier .ttf valide.", "Elige un archivo .ttf válido.", "Выберите действительный файл .ttf.", "Escolha um arquivo .ttf válido."),
        FontWriteFailed => ("无法写入字体目录。请检查可用空间和权限。", "Could not write to the font directory. Check available space and permissions.", "フォントフォルダーに書き込めません。空き容量と権限を確認してください。", "Impossibile scrivere nella cartella dei caratteri. Controlla spazio e permessi.", "Schriftordner nicht beschreibbar. Speicherplatz und Rechte prüfen.", "Écriture impossible dans le dossier des polices. Vérifiez l’espace et les droits.", "No se puede escribir en la carpeta de fuentes. Comprueba el espacio y los permisos.", "Не удалось записать шрифт. Проверьте свободное место и права доступа.", "Não foi possível gravar na pasta de fontes. Confira o espaço e as permissões."),
        OpenWith => (
            "用其他应用打开…", "Open With…", "別のアプリで開く…", "Apri con…",
            "Öffnen mit…", "Ouvrir avec…", "Abrir con…",
            "Открыть с помощью…", "Abrir com…",
        ),
        Copy => (
            "复制", "Copy", "コピー", "Copia", "Kopieren",
            "Copier", "Copiar", "Копировать", "Copiar",
        ),
        Cut => (
            "剪切", "Cut", "切り取り", "Taglia", "Ausschneiden",
            "Couper", "Cortar", "Вырезать", "Recortar",
        ),
        Paste => (
            "粘贴", "Paste", "貼り付け", "Incolla", "Einfügen",
            "Coller", "Pegar", "Вставить", "Colar",
        ),
        Rename => (
            "重命名…", "Rename…", "名前を変更…", "Rinomina…", "Umbenennen…",
            "Renommer…", "Renombrar…", "Переименовать…", "Renomear…",
        ),
        MoveToTrash => (
            "移到废纸篓", "Move to Trash", "ゴミ箱に移動", "Sposta nel cestino",
            "In den Papierkorb", "Mettre à la corbeille", "Mover a la papelera",
            "Переместить в корзину", "Mover para a lixeira",
        ),
        /// The context-menu verb, the prompt title, the empty-state button and
        /// the default name typed into a fresh new-folder prompt.
        NewFolder => (
            "新建文件夹", "New Folder", "新しいフォルダー", "Nuova cartella",
            "Neuer Ordner", "Nouveau dossier", "Nueva carpeta", "Новая папка",
            "Nova pasta",
        ),
        Restore => (
            "还原", "Restore", "復元", "Ripristina", "Wiederherstellen",
            "Restaurer", "Restaurar", "Восстановить", "Restaurar",
        ),
        DeleteForever => (
            "永久删除", "Delete Permanently", "完全に削除",
            "Elimina definitivamente", "Endgültig löschen",
            "Supprimer définitivement", "Eliminar permanentemente",
            "Удалить навсегда", "Excluir permanentemente",
        ),
        EmptyTrash => (
            "清空废纸篓", "Empty Trash", "ゴミ箱を空にする", "Svuota cestino",
            "Papierkorb leeren", "Vider la corbeille", "Vaciar papelera",
            "Очистить корзину", "Esvaziar lixeira",
        ),

        // ---- rename / new-folder prompt ----------------------------------
        PromptRename => (
            "重命名", "Rename", "名前を変更", "Rinomina", "Umbenennen",
            "Renommer", "Renombrar", "Переименовать", "Renomear",
        ),
        PromptName => (
            "名称", "Name", "名前", "Nome", "Name",
            "Nom", "Nombre", "Имя", "Nome",
        ),
        PromptHint => (
            "回车确认 · Esc 取消", "Enter to confirm · Esc to cancel",
            "Enter で確定 · Esc でキャンセル", "Invio per confermare · Esc per annulla",
            "Enter zum Bestätigen · Esc zum Abbrechen",
            "Entrée pour valider · Échap pour annuler",
            "Intro para confirmar · Esc para cancelar",
            "Enter — подтвердить · Esc — отмена",
            "Enter para confirmar · Esc para cancelar",
        ),
        NameRequired => (
            "名称不能为空", "A name is required", "名前を入力してください",
            "Il nome è obbligatorio", "Ein Name ist erforderlich",
            "Un nom est requis", "Se requiere un nombre", "Введите имя",
            "É necessário um nome",
        ),
        NameInvalid => (
            "名称不能包含“/”，也不能是“.”或“..”",
            "A name cannot contain '/' or be '.'/'..'",
            "名前に「/」は使えず、「.」や「..」にもできません",
            "Il nome non può contenere «/» né essere «.» o «..»",
            "Ein Name darf kein „/“ enthalten und nicht „.“ oder „..“ sein",
            "Un nom ne peut pas contenir « / » ni être « . » ou « .. »",
            "El nombre no puede contener «/» ni ser «.» o «..»",
            "Имя не может содержать «/» или быть «.» или «..»",
            "O nome não pode conter “/” nem ser “.” ou “..”",
        ),
        NameExists => (
            "{} 已存在", "{} already exists", "{} は既に存在します",
            "{} esiste già", "{} existiert bereits", "{} existe déjà",
            "{} ya existe", "{} уже существует", "{} já existe",
        ),

        // ---- Open With dialog --------------------------------------------
        OpenWithTitle => (
            "打开方式", "Open With", "開くアプリ", "Apri con", "Öffnen mit",
            "Ouvrir avec", "Abrir con", "Открыть с помощью", "Abrir com",
        ),
        /// `file name — MIME type` under the dialog title.
        FileAndType => (
            "{} — {}", "{} — {}", "{} — {}", "{} — {}", "{} — {}",
            "{} — {}", "{} — {}", "{} — {}", "{} — {}",
        ),
        AlwaysUse => (
            "始终使用", "Always Use", "常に使用", "Usa sempre",
            "Immer verwenden", "Toujours utiliser", "Usar siempre",
            "Всегда использовать", "Usar sempre",
        ),
        Cancel => (
            "取消", "Cancel", "キャンセル", "Annulla", "Abbrechen",
            "Annuler", "Cancelar", "Отмена", "Cancelar",
        ),

        // ---- status bar ---------------------------------------------------
        // Counts are split into one/few/many rows because the status line is
        // the one place a bare number meets a noun. Russian needs all three
        // (1 элемент, 2 элемента, 5 элементов); the other languages repeat
        // their form in the unused row so the catalogue stays a flat table.
        ItemsOne => (
            "{} 个项目", "{} item", "{} 件", "{} elemento", "{} Element",
            "{} élément", "{} elemento", "{} элемент", "{} item",
        ),
        ItemsFew => (
            "{} 个项目", "{} items", "{} 件", "{} elementi", "{} Elemente",
            "{} éléments", "{} elementos", "{} элемента", "{} itens",
        ),
        ItemsMany => (
            "{} 个项目", "{} items", "{} 件", "{} elementi", "{} Elemente",
            "{} éléments", "{} elementos", "{} элементов", "{} itens",
        ),
        SelectedOne => (
            "已选择 {} 项", "{} selected", "{} 件選択", "{} selezionato",
            "{} ausgewählt", "{} sélectionné", "{} seleccionado",
            "выбран {} элемент", "{} selecionado",
        ),
        SelectedFew => (
            "已选择 {} 项", "{} selected", "{} 件選択", "{} selezionati",
            "{} ausgewählt", "{} sélectionnés", "{} seleccionados",
            "выбрано {} элемента", "{} selecionados",
        ),
        SelectedMany => (
            "已选择 {} 项", "{} selected", "{} 件選択", "{} selezionati",
            "{} ausgewählt", "{} sélectionnés", "{} seleccionados",
            "выбрано {} элементов", "{} selecionados",
        ),
        FreeSpace => (
            "{} 可用", "{} available", "{} 使用可能", "{} disponibili",
            "{} verfügbar", "{} disponibles", "{} disponibles", "доступно {}",
            "{} disponíveis",
        ),
        /// The separator between two clauses of the status line.
        StatusJoin => (
            "{} · {}", "{} · {}", "{} · {}", "{} · {}",
            "{} · {}", "{} · {}", "{} · {}", "{} · {}", "{} · {}",
        ),
        StatusSelectedFree => (
            "{} · {} · {}", "{} · {} · {}", "{} · {} · {}", "{} · {} · {}",
            "{} · {} · {}", "{} · {} · {}", "{} · {} · {}", "{} · {} · {}",
            "{} · {} · {}",
        ),
        /// The centred status line while the window shows the trash. The value
        /// is already an `Items*` phrase (number and noun), so this row only
        /// supplies the surrounding clause.
        TrashItems => (
            "废纸篓中有 {}", "{} in Trash", "ゴミ箱に {}", "{} nel cestino",
            "{} im Papierkorb", "{} dans la corbeille",
            "{} en la papelera", "В корзине: {}", "{} na lixeira",
        ),

        // ---- action outcomes ---------------------------------------------
        CopiedItems => (
            "已复制 {} 项", "Copied {} items", "{} 件をコピーしました",
            "{} elementi copiati", "{} Elemente kopiert", "{} éléments copiés",
            "{} elementos copiados", "Скопировано {} элементов", "{} itens copiados",
        ),
        CutItems => (
            "已剪切 {} 项", "Cut {} items", "{} 件を切り取りました",
            "{} elementi tagliati", "{} Elemente ausgeschnitten",
            "{} éléments coupés", "{} elementos cortados",
            "Вырезано {} элементов", "{} itens recortados",
        ),
        PastedItems => (
            "已粘贴 {} 项", "Pasted {} items", "{} 件を貼り付けました",
            "{} elementi incollati", "{} Elemente eingefügt",
            "{} éléments collés", "{} elementos pegados",
            "Вставлено {} элементов", "{} itens colados",
        ),
        PastedRenamed => (
            "已粘贴 {} 项（{} 项重命名）", "Pasted {} items ({} renamed)",
            "{} 件を貼り付けました（{} 件の名前を変更）",
            "{} elementi incollati ({} rinominati)",
            "{} Elemente eingefügt ({} umbenannt)",
            "{} éléments collés ({} renommés)",
            "{} elementos pegados ({} renombrados)",
            "Вставлено {} элементов ({} переименовано)",
            "{} itens colados ({} renomeados)",
        ),
        MovedItems => (
            "已移动 {} 项到 {}", "Moved {} items to {}",
            "{} 件を {} に移動しました", "{} elementi spostati in {}",
            "{} Elemente nach {} verschoben", "{} éléments déplacés vers {}",
            "{} elementos movidos a {}", "Перемещено {} элементов в {}",
            "{} itens movidos para {}",
        ),
        TrashedItems => (
            "已将 {} 项移到废纸篓", "Moved {} items to Trash",
            "{} 件をゴミ箱に移動しました", "{} elementi spostati nel cestino",
            "{} Elemente in den Papierkorb verschoben",
            "{} éléments mis à la corbeille", "{} elementos movidos a la papelera",
            "Перемещено в корзину: {} элементов", "{} itens movidos para a lixeira",
        ),
        RestoredItems => (
            "已还原 {} 项", "Restored {} items", "{} 件を復元しました",
            "{} elementi ripristinati", "{} Elemente wiederhergestellt",
            "{} éléments restaurés", "{} elementos restaurados",
            "Восстановлено {} элементов", "{} itens restaurados",
        ),
        DeletedItems => (
            "已永久删除 {} 项", "Permanently deleted {} items",
            "{} 件を完全に削除しました", "{} elementi eliminati definitivamente",
            "{} Elemente endgültig gelöscht", "{} éléments supprimés définitivement",
            "{} elementos eliminados permanentemente",
            "Удалено навсегда: {} элементов", "{} itens excluídos permanentemente",
        ),
        EmptiedTrash => (
            "已清空废纸篓（{} 项）", "Emptied Trash ({} items)",
            "ゴミ箱を空にしました（{} 件）", "Cestino svuotato ({} elementi)",
            "Papierkorb geleert ({} Elemente)", "Corbeille vidée ({} éléments)",
            "Papelera vaciada ({} elementos)", "Корзина очищена ({} элементов)",
            "Lixeira esvaziada ({} itens)",
        ),
        RenamedTo => (
            "已重命名为 {}", "Renamed to {}", "{} に名前を変更しました",
            "Rinominato in {}", "Umbenannt in {}", "Renommé en {}",
            "Renombrado a {}", "Переименовано в {}", "Renomeado para {}",
        ),
        FolderCreated => (
            "已创建 {}", "Created {}", "{} を作成しました",
            "Cartella {} creata", "Ordner {} erstellt", "Dossier {} créé",
            "Carpeta {} creada", "Создана папка {}", "Pasta {} criada",
        ),
        FolderCreateFailed => (
            "无法创建 {}：{}", "Could not create {}: {}",
            "{} を作成できません：{}", "Impossibile creare {}: {}",
            "{} konnte nicht erstellt werden: {}", "Impossible de créer {} : {}",
            "No se pudo crear {}: {}", "Не удалось создать {}: {}",
            "Não foi possível criar {}: {}",
        ),

        // ---- errors -------------------------------------------------------
        /// The error view's heading when the current directory cannot be
        /// read. The design's `states.html` files/error box uses it verbatim.
        ErrorLocationTitle => (
            "无法读取此位置", "Can't read this location", "この場所を読み取れません",
            "Impossibile leggere questa posizione",
            "Dieser Ort kann nicht gelesen werden",
            "Impossible de lire cet emplacement",
            "No se puede leer esta ubicación",
            "Не удалось прочитать это место",
            "Não é possível ler este local",
        ),
        /// The design's error box body for a permission failure. Shown only
        /// when the OS actually returns `PermissionDenied`; a missing path or
        /// a file is a different failure and gets its own row instead.
        ErrorPermissionBody => (
            "权限不足。系统空间只读，应用只能访问自己的 App Space。",
            "Permission denied. The system space is read-only; apps can only \
             access their own App Space.",
            "権限がありません。システム領域は読み取り専用で、アプリは自分の \
             App Space にのみアクセスできます。",
            "Autorizzazione negata. Lo spazio di sistema è di sola lettura; \
             le app possono accedere solo al proprio App Space.",
            "Keine Berechtigung. Der Systembereich ist schreibgeschützt; Apps \
             können nur auf ihren eigenen App Space zugreifen.",
            "Autorisation refusée. L'espace système est en lecture seule ; les \
             applications ne peuvent accéder qu'à leur propre App Space.",
            "Permiso denegado. El espacio del sistema es de solo lectura; las \
             aplicaciones solo pueden acceder a su propio App Space.",
            "Доступ запрещён. Системное пространство доступно только для \
             чтения; приложения могут обращаться только к своему App Space.",
            "Permissão negada. O espaço do sistema é somente leitura; os \
             aplicativos só podem acessar o próprio App Space.",
        ),
        ErrorNotFoundBody => (
            "此位置不存在。", "This location does not exist.",
            "この場所は存在しません。", "Questa posizione non esiste.",
            "Dieser Ort existiert nicht.", "Cet emplacement n'existe pas.",
            "Esta ubicación no existe.", "Этого места не существует.",
            "Este local não existe.",
        ),
        ErrorNotDirectoryBody => (
            "这不是文件夹。", "This is not a folder.", "これはフォルダーではありません。",
            "Questa non è una cartella.", "Dies ist kein Ordner.",
            "Ce n'est pas un dossier.", "Esto no es una carpeta.",
            "Это не папка.", "Isto não é uma pasta.",
        ),
        /// Any other OS read failure; the reason is inserted unchanged.
        ErrorOsBody => (
            "系统错误：{}", "System error: {}", "システムエラー：{}",
            "Errore di sistema: {}", "Systemfehler: {}",
            "Erreur système : {}", "Error del sistema: {}",
            "Системная ошибка: {}", "Erro do sistema: {}",
        ),
        Retry => (
            "重试", "Retry", "再試行", "Riprova", "Erneut versuchen",
            "Réessayer", "Reintentar", "Повторить", "Tentar novamente",
        ),
        /// The design's `files/error` second button: leave the unreadable
        /// location for the user's home directory.
        GoHome => (
            "返回主目录", "Go Home", "ホームに戻る", "Vai alla home",
            "Zum persönlichen Ordner", "Retour à l'accueil",
            "Ir a la carpeta personal", "Вернуться в домашнюю папку",
            "Ir para a pasta pessoal",
        ),
        /// A path and the OS reason; the colon is part of the translation
        /// because Chinese and Japanese set it full-width.
        ErrorPath => (
            "{}：{}", "{}: {}", "{}：{}", "{}: {}", "{}: {}",
            "{} : {}", "{}: {}", "{}: {}", "{}: {}",
        ),
        NoApplication => (
            "没有应用可以打开 {}（{}）", "No application can open {} ({})",
            "{} を開けるアプリがありません（{}）",
            "Nessuna applicazione può aprire {} ({})",
            "Keine Anwendung kann {} öffnen ({})",
            "Aucune application ne peut ouvrir {} ({})",
            "Ninguna aplicación puede abrir {} ({})",
            "Нет приложения для открытия {} ({})",
            "Nenhum aplicativo pode abrir {} ({})",
        ),
        ChooseApplication => (
            "选择用于打开 {} 的应用", "Choose an application for {}",
            "{} を開くアプリを選択", "Scegli un'applicazione per {}",
            "Anwendung zum Öffnen von {} wählen",
            "Choisir une application pour {}", "Elegir una aplicación para {}",
            "Выберите приложение для {}", "Escolha um aplicativo para {}",
        ),
        OpeningWith => (
            "正在打开 {}（使用 {}）", "Opening {} with {}",
            "{} を {} で開いています", "Apertura di {} con {}",
            "{} wird mit {} geöffnet", "Ouverture de {} avec {}",
            "Abriendo {} con {}", "Открытие {} с помощью {}", "Abrindo {} com {}",
        ),
        DefaultNowOpens => (
            "{} 现在用于打开 {}", "{} now opens {}",
            "{} が {} を開くようになりました", "{} ora apre {}",
            "{} öffnet jetzt {}", "{} ouvre désormais {}", "{} ahora abre {}",
            "{} теперь открывает {}", "{} agora abre {}",
        ),
        OpenFailed => (
            "无法启动 aurora-open：{}", "Could not run aurora-open: {}",
            "aurora-open を起動できません：{}",
            "Impossibile avviare aurora-open: {}",
            "aurora-open konnte nicht gestartet werden: {}",
            "Impossible de lancer aurora-open : {}",
            "No se pudo ejecutar aurora-open: {}",
            "Не удалось запустить aurora-open: {}",
            "Não foi possível executar aurora-open: {}",
        ),
        DefaultSaveFailed => (
            "无法保存默认应用：{}", "Could not save the default: {}",
            "既定のアプリを保存できません：{}",
            "Impossibile salvare l'applicazione predefinita: {}",
            "Standardanwendung konnte nicht gespeichert werden: {}",
            "Impossible d'enregistrer l'application par défaut : {}",
            "No se pudo guardar la aplicación predeterminada: {}",
            "Не удалось сохранить приложение по умолчанию: {}",
            "Não foi possível salvar o aplicativo padrão: {}",
        ),

        // ---- drag and empty states ---------------------------------------
        NothingToDrop => (
            "没有可放置的目标", "Nothing to drop onto", "ドロップ先がありません",
            "Nessuna destinazione di rilascio", "Kein Ziel zum Ablegen",
            "Aucune destination de dépôt", "No hay destino donde soltar",
            "Нет цели для перемещения", "Nenhum destino para soltar",
        ),
        /// The drag label for a multi-item selection (one item shows its name).
        DragItems => (
            "{} 项", "{} items", "{} 件", "{} elementi", "{} Elemente",
            "{} éléments", "{} elementos", "{} элементов", "{} itens",
        ),
        EmptyTrashHeading => (
            "废纸篓是空的", "Trash is empty", "ゴミ箱は空です",
            "Il cestino è vuoto", "Der Papierkorb ist leer",
            "La corbeille est vide", "La papelera está vacía",
            "Корзина пуста", "A lixeira está vazia",
        ),
        EmptyTrashBody => (
            "删除的文件会先放在这里，清空后才会真正移除。",
            "Deleted files are kept here until you empty the trash.",
            "削除したファイルはここに保管され、ゴミ箱を空にすると完全に削除されます。",
            "I file eliminati restano qui finché non svuoti il cestino.",
            "Gelöschte Dateien bleiben hier, bis der Papierkorb geleert wird.",
            "Les fichiers supprimés restent ici jusqu'à ce que vous vidiez la corbeille.",
            "Los archivos eliminados se guardan aquí hasta que vacíes la papelera.",
            "Удалённые файлы хранятся здесь, пока корзина не будет очищена.",
            "Os arquivos excluídos ficam aqui até você esvaziar a lixeira.",
        ),
        EmptyFolderHeading => (
            "此文件夹为空", "This folder is empty", "このフォルダーは空です",
            "Questa cartella è vuota", "Dieser Ordner ist leer",
            "Ce dossier est vide", "Esta carpeta está vacía", "Эта папка пуста",
            "Esta pasta está vazia",
        ),
        EmptyFolderBody => (
            "将文件拖到这里，或使用「新建」创建内容。",
            "Drag files here, or use New to create something.",
            "ファイルをここにドラッグするか、「新規」で作成します。",
            "Trascina qui i file oppure usa «Nuovo» per creare.",
            "Dateien hierher ziehen oder mit „Neu“ etwas erstellen.",
            "Déposez des fichiers ici ou utilisez « Nouveau » pour créer.",
            "Arrastra archivos aquí o usa «Nuevo» para crear.",
            "Перетащите файлы сюда или создайте их кнопкой «Создать».",
            "Arraste arquivos aqui ou use «Novo» para criar.",
        ),

        /// The modified column for a file changed today, local time.
        TodayTime => (
            "今天 {}", "Today {}", "今日 {}", "Oggi {}", "Heute {}",
            "Aujourd'hui {}", "Hoy {}", "Сегодня {}", "Hoje {}",
        ),
        /// The modified column for a file changed yesterday, local time.
        YesterdayTime => (
            "昨天 {}", "Yesterday {}", "昨日 {}", "Ieri {}", "Gestern {}",
            "Hier {}", "Ayer {}", "Вчера {}", "Ontem {}",
        ),

        // ---- list type column --------------------------------------------
        KindFolder => (
            "文件夹", "Folder", "フォルダー", "Cartella", "Ordner",
            "Dossier", "Carpeta", "Папка", "Pasta",
        ),
        KindText => (
            "文本", "Text", "テキスト", "Testo", "Text",
            "Texte", "Texto", "Текст", "Texto",
        ),
        KindExtension => (
            "{} 文件", "{} file", "{} ファイル", "File {}", "{}-Datei",
            "Fichier {}", "Archivo {}", "Файл {}", "Arquivo {}",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, Language, TEST_LOCK};
    use crate::settings::Settings;

    fn placeholders(text: &str) -> usize {
        text.matches("{}").count()
    }

    /// The macro cannot see inside a row, so every language must agree on the
    /// placeholder count or `one`/`two`/`three` silently drops a value.
    #[test]
    fn every_language_uses_the_same_placeholders() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert!(!ALL.is_empty(), "the Files catalogue has no keys");
        for key in ALL {
            let row = row(*key);
            let expected = placeholders(row[0]);
            for (index, text) in row.iter().enumerate() {
                assert_eq!(
                    placeholders(text),
                    expected,
                    "{key:?} has a different placeholder count in language index {index}"
                );
            }
        }
    }

    #[test]
    fn templates_fill_in_order() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        i18n::set_pseudo_locale(false);
        i18n::set_language(Language::ZhCn);
        assert_eq!(two(Key::WindowTitle, "文件", "下载"), "文件 — 下载");
        assert_eq!(one(Key::ItemsMany, 5), "5 个项目");
        assert_eq!(
            three(
                Key::StatusSelectedFree,
                one(Key::ItemsMany, 5),
                one(Key::SelectedOne, 1),
                one(Key::FreeSpace, "124.8 GiB"),
            ),
            "5 个项目 · 已选择 1 项 · 124.8 GiB 可用"
        );
        assert_eq!(two(Key::MovedItems, 2, "项目"), "已移动 2 项到 项目");
        assert_eq!(one(Key::FolderCreated, "设计"), "已创建 设计");
        assert_eq!(t(Key::ErrorLocationTitle), "无法读取此位置");
        assert_eq!(one(Key::ErrorOsBody, "EIO"), "系统错误：EIO");
        assert_eq!(t(Key::Retry), "重试");
        assert_eq!(t(Key::GoHome), "返回主目录");

        i18n::set_language(Language::En);
        assert_eq!(
            two(
                Key::StatusJoin,
                one(Key::ItemsMany, 5),
                one(Key::SelectedMany, 1),
            ),
            "5 items · 1 selected"
        );
        assert_eq!(one(Key::DragItems, 3), "3 items");

        i18n::set_language(Language::Ja);
        assert_eq!(
            two(Key::OpeningWith, "a.txt", "Text Editor"),
            "a.txt を Text Editor で開いています"
        );
        i18n::set_language(Language::ZhCn);
    }

    /// The language is per-user state in `settings.json`; the file manager
    /// copies it into the process catalogue at startup and on mtime changes.
    #[test]
    fn the_settings_language_selects_the_catalogue() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        i18n::set_pseudo_locale(false);
        let settings = Settings {
            language: Language::De,
            ..Settings::default()
        };
        i18n::set_language(settings.language);
        assert_eq!(i18n::language(), Language::De);
        assert_eq!(t(Key::AppName), "Dateien");
        assert_eq!(t(Key::Restore), "Wiederherstellen");
        assert_eq!(t(Key::ItemsMany), "{} Elemente");
        assert_eq!(t(Key::ColumnDeleted), "Gelöscht");
        assert_ne!(t(Key::ColumnDeleted), t(Key::ColumnModified));
        assert_eq!(t(Key::Retry), "Erneut versuchen");
        assert_eq!(t(Key::ErrorNotDirectoryBody), "Dies ist kein Ordner.");
        i18n::set_language(Language::ZhCn);
    }

    #[test]
    fn status_counts_have_singular_and_plural_rows() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        i18n::set_pseudo_locale(false);
        i18n::set_language(Language::En);
        assert_eq!(one(Key::ItemsOne, 1), "1 item");
        assert_eq!(one(Key::ItemsMany, 2), "2 items");
        i18n::set_language(Language::De);
        assert_eq!(one(Key::ItemsOne, 1), "1 Element");
        assert_eq!(one(Key::ItemsMany, 2), "2 Elemente");
        i18n::set_language(Language::Ru);
        assert_eq!(one(Key::ItemsOne, 1), "1 элемент");
        assert_eq!(one(Key::ItemsFew, 2), "2 элемента");
        assert_eq!(one(Key::ItemsMany, 5), "5 элементов");
        i18n::set_language(Language::Fr);
        assert_eq!(one(Key::ItemsOne, 1), "1 élément");
        assert_eq!(one(Key::ItemsMany, 2), "2 éléments");
        i18n::set_language(Language::ZhCn);
    }
}
