//! Settings app-local strings.
//!
//! The shared catalogue ([`crate::i18n`]) owns the nav labels, page titles and
//! the page subtitles the launcher also reads. Everything a Settings page
//! paints inside its cards — row labels, descriptions, buttons, badges and the
//! status lines the window builds itself — lives here, because it is only ever
//! drawn by this process.
//!
//! Owned by the Settings migration: edit only this file, not [`crate::i18n`]
//! and not another app's module. Row order is the one in
//! [`crate::i18n::Language`]: zh-Hans, en, ja, it, de, fr, es, ru, pt-BR.
//!
//! Two rules the pages rely on:
//!
//! - `{}` placeholders are filled left to right by `one`/`two`/`three`; a
//!   status line is never assembled from translated fragments.
//! - A language's own name is never in this catalogue. The language page keeps
//!   [`crate::i18n::Language::label`] so a user who switches to a language they
//!   cannot read still finds the way back.

use super::catalogue;

catalogue! {
    /// A Settings page-body string, resolved through the shared pseudo-locale
    /// flag.
    pub enum Key {
        Accounts => ("账户", "Accounts", "アカウント", "Account", "Konten", "Comptes", "Cuentas", "Учётные записи", "Contas"),
        AccountsSubtitle => ("管理这台设备上的本地账户。", "Manage local accounts on this device.", "この端末のローカルアカウントを管理します。", "Gestisci gli account locali del dispositivo.", "Lokale Konten auf diesem Gerät verwalten.", "Gérez les comptes locaux de cet appareil.", "Gestiona las cuentas locales de este dispositivo.", "Управляйте локальными учётными записями этого устройства.", "Gerencie as contas locais deste dispositivo."),
        LocalAccounts => ("本地账户", "Local accounts", "ローカルアカウント", "Account locali", "Lokale Benutzerkonten", "Comptes locaux", "Cuentas locales", "Локальные записи", "Contas locais"),
        AccountAdd => ("添加账户", "Add account", "アカウントを追加", "Aggiungi account", "Konto hinzufügen", "Ajouter un compte", "Añadir cuenta", "Добавить запись", "Adicionar conta"),
        AccountView => ("查看", "View", "表示", "Mostra", "Anzeigen", "Voir", "Ver", "Просмотр", "Ver"),
        AccountLoginMode => ("登录方式", "Sign-in method", "ログイン方法", "Metodo di accesso", "Anmeldemethode", "Mode de connexion", "Método de inicio", "Способ входа", "Método de login"),
        AccountLogin => ("登录器", "Sign-in screen", "ログイン画面", "Schermata di accesso", "Anmeldebildschirm", "Écran de connexion", "Pantalla de inicio", "Экран входа", "Tela de login"),
        AccountLoginNote => ("开机显示本地账户。", "Shows local accounts at startup.", "起動時にローカルアカウントを表示します。", "Mostra gli account locali all’avvio.", "Zeigt beim Start lokale Konten an.", "Affiche les comptes locaux au démarrage.", "Muestra las cuentas locales al arrancar.", "Показывает локальные записи при запуске.", "Mostra contas locais na inicialização."),
        AccountLegacy => ("旧版登录方式", "Legacy sign-in", "従来のログイン", "Accesso precedente", "Bisherige Anmeldung", "Ancien mode de connexion", "Inicio de sesión anterior", "Прежний способ входа", "Login anterior"),
        AccountLegacyNote => ("启用登录器后，可在开机时选择账户。", "Enable the sign-in screen to choose an account at startup.", "ログイン画面を有効にすると、起動時にアカウントを選べます。", "Attiva la schermata di accesso per scegliere un account all’avvio.", "Mit dem Anmeldebildschirm lässt sich beim Start ein Konto auswählen.", "Activez l’écran de connexion pour choisir un compte au démarrage.", "Activa la pantalla de inicio para elegir una cuenta al arrancar.", "Включите экран входа, чтобы выбирать запись при запуске.", "Ative a tela de login para escolher uma conta na inicialização."),
        AccountLoginEnable => ("启用登录器", "Enable sign-in screen", "ログイン画面を有効にする", "Attiva schermata", "Anmeldebildschirm aktivieren", "Activer l’écran", "Activar pantalla", "Включить экран входа", "Ativar tela de login"),
        AccountLoginPending => ("登录器已启用", "Sign-in screen enabled", "ログイン画面を有効にしました", "Schermata attivata", "Anmeldebildschirm aktiviert", "Écran de connexion activé", "Pantalla de inicio activada", "Экран входа включён", "Tela de login ativada"),
        AccountAfterRestart => ("重启后生效。", "Takes effect after restart.", "再起動後に有効になります。", "Effettivo dopo il riavvio.", "Wird nach dem Neustart wirksam.", "Prend effet après redémarrage.", "Se aplica tras reiniciar.", "Вступит в силу после перезапуска.", "Entra em vigor após reiniciar."),
        AccountCurrent => ("当前账户", "Current account", "現在のアカウント", "Account corrente", "Aktuelles Konto", "Compte actuel", "Cuenta actual", "Текущая запись", "Conta atual"),
        AccountStandard => ("标准账户", "Standard account", "標準アカウント", "Account standard", "Standardkonto", "Compte standard", "Cuenta estándar", "Стандартная запись", "Conta padrão"),
        AccountAdmin => ("管理员", "Administrator", "管理者", "Amministratore", "Administrator", "Administrateur", "Administrador", "Администратор", "Administrador"),
        AccountDisabled => ("已禁用", "Disabled", "無効", "Disattivato", "Deaktiviert", "Désactivé", "Desactivada", "Отключена", "Desativada"),
        AccountBack => ("返回", "Back", "戻る", "Indietro", "Zurück", "Retour", "Atrás", "Назад", "Voltar"),
        AccountProfile => ("资料", "Profile", "プロフィール", "Profilo", "Profil", "Profil", "Perfil", "Профиль", "Perfil"),
        AccountProfileLabel => ("显示名称与头像", "Display name and avatar", "表示名とアバター", "Nome visualizzato e avatar", "Anzeigename und Avatar", "Nom affiché et avatar", "Nombre visible y avatar", "Имя и аватар", "Nome de exibição e avatar"),
        AccountEdit => ("编辑资料", "Edit profile", "プロフィールを編集", "Modifica profilo", "Profil bearbeiten", "Modifier le profil", "Editar perfil", "Изменить профиль", "Editar perfil"),
        AccountPassword => ("密码", "Password", "パスワード", "Password", "Passwort", "Mot de passe", "Contraseña", "Пароль", "Senha"),
        AccountNewPassword => ("新密码", "New password", "新しいパスワード", "Nuova password", "Neues Passwort", "Nouveau mot de passe", "Nueva contraseña", "Новый пароль", "Nova senha"),
        AccountConfirmPassword => ("确认密码", "Confirm password", "パスワードを確認", "Conferma password", "Passwort bestätigen", "Confirmer le mot de passe", "Confirmar contraseña", "Подтвердите пароль", "Confirmar senha"),
        AccountChangePassword => ("更改密码", "Change password", "パスワードを変更", "Cambia password", "Passwort ändern", "Changer le mot de passe", "Cambiar contraseña", "Изменить пароль", "Alterar senha"),
        AccountResetPassword => ("重设密码", "Reset password", "パスワードをリセット", "Reimposta password", "Passwort zurücksetzen", "Réinitialiser le mot de passe", "Restablecer contraseña", "Сбросить пароль", "Redefinir senha"),
        AccountType => ("账户类型", "Account type", "アカウントの種類", "Tipo di account", "Kontotyp", "Type de compte", "Tipo de cuenta", "Тип записи", "Tipo de conta"),
        AccountChangeType => ("更改账户类型", "Change account type", "アカウントの種類を変更", "Cambia tipo di account", "Kontotyp ändern", "Changer le type de compte", "Cambiar tipo de cuenta", "Изменить тип записи", "Alterar tipo de conta"),
        AccountLoginPermission => ("登录权限", "Sign-in permission", "ログイン権限", "Autorizzazione di accesso", "Anmeldeberechtigung", "Autorisation de connexion", "Permiso de inicio", "Разрешение на вход", "Permissão de login"),
        AccountLoginAllowed => ("允许登录", "Sign-in allowed", "ログイン可能", "Accesso consentito", "Anmeldung erlaubt", "Connexion autorisée", "Inicio permitido", "Вход разрешён", "Login permitido"),
        AccountLoginBlocked => ("已禁用登录", "Sign-in disabled", "ログインは無効です", "Accesso disattivato", "Anmeldung gesperrt", "Connexion désactivée", "Inicio desactivado", "Вход отключён", "Login desativado"),
        AccountDisable => ("禁用登录", "Disable sign-in", "ログインを無効にする", "Disattiva accesso", "Anmeldung sperren", "Désactiver la connexion", "Desactivar inicio", "Отключить вход", "Desativar login"),
        AccountEnable => ("启用登录", "Enable sign-in", "ログインを有効にする", "Attiva accesso", "Anmeldung erlauben", "Activer la connexion", "Activar inicio", "Разрешить вход", "Ativar login"),
        AccountSessions => ("会话", "Sessions", "セッション", "Sessioni", "Sitzungen", "Sessions", "Sesiones", "Сеансы", "Sessões"),
        AccountSessionCount => ("{} 个会话", "Sessions: {}", "{} 件のセッション", "Sessioni: {}", "Sitzungen: {}", "Sessions : {}", "Sesiones: {}", "Сеансов: {}", "Sessões: {}"),
        AccountNoSessions => ("没有会话", "No sessions", "セッションなし", "Nessuna sessione", "Keine Sitzungen", "Aucune session", "Sin sesiones", "Нет сеансов", "Nenhuma sessão"),
        AccountLocalSessions => ("本地会话", "Local sessions", "ローカルセッション", "Sessioni locali", "Lokale Sitzungen", "Sessions locales", "Sesiones locales", "Локальные сеансы", "Sessões locais"),
        AccountLocalSession => ("本地桌面", "Local desktop", "ローカルデスクトップ", "Desktop locale", "Lokaler Desktop", "Bureau local", "Escritorio local", "Локальный рабочий стол", "Área de trabalho local"),
        AccountViewSessions => ("查看会话", "View sessions", "セッションを表示", "Mostra sessioni", "Sitzungen anzeigen", "Voir les sessions", "Ver sesiones", "Показать сеансы", "Ver sessões"),
        AccountEndSession => ("结束会话", "End session", "セッションを終了", "Termina sessione", "Sitzung beenden", "Terminer la session", "Cerrar sesión", "Завершить сеанс", "Encerrar sessão"),
        AccountEndNote => ("将结束 {} 的本地桌面会话（{}）。未保存的工作可能丢失。", "End the local desktop session for {} ({}). Unsaved work may be lost.", "{} のローカルセッション（{}）を終了します。未保存の作業は失われることがあります。", "Termina la sessione locale di {} ({}). Il lavoro non salvato potrebbe andare perso.", "Die lokale Desktopsitzung von {} ({}) wird beendet. Ungespeicherte Arbeit kann verloren gehen.", "Termine la session locale de {} ({}). Le travail non enregistré peut être perdu.", "Se cerrará la sesión local de {} ({}). Podrían perderse los cambios sin guardar.", "Локальный сеанс {} ({}) завершится. Несохранённые изменения могут быть потеряны.", "Encerra a sessão local de {} ({}). Alterações não salvas podem ser perdidas."),
        AccountDelete => ("删除账户", "Delete account", "アカウントを削除", "Elimina account", "Konto löschen", "Supprimer le compte", "Eliminar cuenta", "Удалить запись", "Excluir conta"),
        AccountRemove => ("移除本地账户", "Remove local account", "ローカルアカウントを削除", "Rimuovi account locale", "Lokales Konto entfernen", "Retirer le compte local", "Quitar cuenta local", "Удалить локальную запись", "Remover conta local"),
        AccountKeepHome => ("主目录和其中的文件会保留。", "The home folder and its files will be kept.", "ホームフォルダーとファイルは保持されます。", "La cartella home e i file saranno conservati.", "Der persönliche Ordner und seine Dateien bleiben erhalten.", "Le dossier personnel et ses fichiers seront conservés.", "Se conservarán la carpeta personal y sus archivos.", "Домашняя папка и её файлы сохранятся.", "A pasta pessoal e seus arquivos serão mantidos."),
        AccountCloseSessions => ("请先结束该账户的会话。", "End this account’s sessions first.", "先にこのアカウントのセッションを終了してください。", "Prima termina le sessioni dell’account.", "Beende zuerst die Sitzungen dieses Kontos.", "Terminez d’abord les sessions de ce compte.", "Cierra primero las sesiones de esta cuenta.", "Сначала завершите сеансы этой записи.", "Encerre primeiro as sessões desta conta."),
        AccountProtected => ("当前账户不可执行此操作。", "This action is unavailable for the current account.", "現在のアカウントではこの操作を実行できません。", "Azione non disponibile per l’account corrente.", "Für das aktuelle Konto ist diese Aktion gesperrt.", "Cette action est indisponible pour le compte actuel.", "Esta acción no está disponible para la cuenta actual.", "Действие недоступно для текущей записи.", "Esta ação não está disponível para a conta atual."),
        AccountLastAdmin => ("必须保留至少一个可登录的管理员。", "Keep at least one administrator who can sign in.", "ログインできる管理者を少なくとも一人残してください。", "Mantieni almeno un amministratore con accesso.", "Mindestens ein Administrator muss sich anmelden können.", "Gardez au moins un administrateur autorisé à se connecter.", "Mantén al menos un administrador que pueda iniciar sesión.", "Должен остаться хотя бы один администратор с доступом.", "Mantenha ao menos um administrador que possa entrar."),
        AccountUsername => ("用户名", "Username", "ユーザー名", "Nome utente", "Benutzername", "Nom d’utilisateur", "Nombre de usuario", "Имя пользователя", "Nome de usuário"),
        AccountUsernameHint => ("用小写字母或下划线开头，可含数字和短横线。", "Start with a lowercase letter or underscore. Digits and hyphens are allowed.", "英小文字またはアンダースコアで始め、数字とハイフンを使用できます。", "Inizia con una minuscola o un trattino basso. Puoi usare numeri e trattini.", "Mit Kleinbuchstaben oder Unterstrich beginnen. Ziffern und Bindestriche sind erlaubt.", "Commencez par une minuscule ou un tiret bas. Chiffres et traits d’union sont permis.", "Empieza con una minúscula o un guion bajo. Se permiten cifras y guiones.", "Начните со строчной латинской буквы или подчёркивания. Разрешены цифры и дефисы.", "Comece com letra minúscula ou sublinhado. Números e hifens são permitidos."),
        AccountDisplayName => ("显示名称", "Display name", "表示名", "Nome visualizzato", "Anzeigename", "Nom affiché", "Nombre visible", "Отображаемое имя", "Nome de exibição"),
        AccountAvatar => ("头像", "Avatar", "アバター", "Avatar", "Avatar", "Avatar", "Avatar", "Аватар", "Avatar"),
        AccountAvatarDefault => ("默认", "Default", "既定", "Predefinito", "Standard", "Par défaut", "Predeterminado", "По умолчанию", "Padrão"),
        AccountAvatarMint => ("薄荷", "Mint", "ミント", "Menta", "Minze", "Menthe", "Menta", "Мятный", "Menta"),
        AccountAvatarBlue => ("星蓝", "Star blue", "スターブルー", "Blu stellare", "Sternblau", "Bleu étoile", "Azul estelar", "Звёздно-синий", "Azul estelar"),
        AccountAvatarViolet => ("星紫", "Star violet", "スターバイオレット", "Viola stellare", "Sternviolett", "Violet étoile", "Violeta estelar", "Звёздно-фиолетовый", "Violeta estelar"),
        AccountAvatarAmber => ("琥珀", "Amber", "アンバー", "Ambra", "Bernstein", "Ambre", "Ámbar", "Янтарный", "Âmbar"),
        AccountCancel => ("取消", "Cancel", "キャンセル", "Annulla", "Abbrechen", "Annuler", "Cancelar", "Отмена", "Cancelar"),
        AccountSave => ("保存", "Save", "保存", "Salva", "Speichern", "Enregistrer", "Guardar", "Сохранить", "Salvar"),
        AccountRetry => ("重试", "Retry", "再試行", "Riprova", "Erneut versuchen", "Réessayer", "Reintentar", "Повторить", "Tentar novamente"),
        AccountApply => ("应用更改", "Apply changes", "変更を適用", "Applica modifiche", "Änderungen anwenden", "Appliquer", "Aplicar cambios", "Применить", "Aplicar alterações"),
        AccountCreatedNote => ("新账户会出现在登录器中。", "The new account will appear on the sign-in screen.", "新しいアカウントはログイン画面に表示されます。", "Il nuovo account comparirà nella schermata di accesso.", "Das neue Konto erscheint auf dem Anmeldebildschirm.", "Le nouveau compte apparaîtra sur l’écran de connexion.", "La nueva cuenta aparecerá en la pantalla de inicio.", "Новая запись появится на экране входа.", "A nova conta aparecerá na tela de login."),
        AccountVerify => ("保存时，系统会要求验证身份。", "The system will ask you to authenticate when you save.", "保存時に認証が必要になります。", "Il sistema chiederà di autenticarti al salvataggio.", "Beim Speichern ist eine Authentifizierung erforderlich.", "Le système demandera une authentification à l’enregistrement.", "El sistema pedirá autenticación al guardar.", "При сохранении потребуется подтвердить личность.", "O sistema pedirá autenticação ao salvar."),
        AccountRoleNote => ("管理员可以更改系统设置和管理其他账户。", "Administrators can change system settings and manage other accounts.", "管理者はシステム設定の変更や他のアカウントの管理ができます。", "Gli amministratori possono modificare le impostazioni e gestire altri account.", "Administratoren können Systemeinstellungen ändern und andere Konten verwalten.", "Les administrateurs peuvent modifier le système et gérer les autres comptes.", "Los administradores pueden cambiar ajustes y gestionar otras cuentas.", "Администраторы могут менять настройки системы и управлять другими записями.", "Administradores podem alterar configurações do sistema e gerenciar outras contas."),
        AccountDisableNote => ("此账户将无法登录。账户及其文件会保留。", "This account will be unable to sign in. Its files will be kept.", "このアカウントではログインできなくなります。ファイルは保持されます。", "L’account non potrà accedere. I file saranno conservati.", "Dieses Konto kann sich dann nicht anmelden. Seine Dateien bleiben erhalten.", "Ce compte ne pourra plus se connecter. Ses fichiers seront conservés.", "Esta cuenta no podrá iniciar sesión. Sus archivos se conservarán.", "Вход для этой записи будет отключён. Файлы сохранятся.", "Esta conta não poderá entrar. Seus arquivos serão mantidos."),
        AccountEnableNote => ("此账户将可以再次登录。", "This account will be able to sign in again.", "このアカウントで再びログインできます。", "L’account potrà accedere di nuovo.", "Dieses Konto kann sich wieder anmelden.", "Ce compte pourra de nouveau se connecter.", "Esta cuenta podrá volver a iniciar sesión.", "Эта запись снова сможет входить.", "Esta conta poderá entrar novamente."),
        AccountDeleteNote => ("此操作将移除该账户。主目录和其中的文件会保留。", "The account will be removed. Its home folder and files will be kept.", "アカウントを削除します。ホームフォルダーとファイルは保持されます。", "L’account sarà rimosso. La cartella home e i file saranno conservati.", "Das Konto wird gelöscht. Sein persönlicher Ordner und seine Dateien bleiben erhalten.", "Le compte sera supprimé. Son dossier personnel et ses fichiers seront conservés.", "Se eliminará la cuenta. Se conservarán su carpeta personal y sus archivos.", "Запись будет удалена. Домашняя папка и файлы сохранятся.", "A conta será excluída. A pasta pessoal e os arquivos serão mantidos."),
        AccountMigrateNote => ("重启后，开机将显示本地账户列表。当前账户和文件会保留。", "After restart, the sign-in screen will list local accounts. Your account and files will be kept.", "再起動後にローカルアカウント一覧が表示されます。現在のアカウントとファイルは保持されます。", "Dopo il riavvio appariranno gli account locali. L’account attuale e i file saranno conservati.", "Nach dem Neustart werden lokale Konten angezeigt. Dein Konto und deine Dateien bleiben erhalten.", "Après redémarrage, les comptes locaux seront listés. Votre compte et vos fichiers seront conservés.", "Tras reiniciar se mostrarán las cuentas locales. Tu cuenta y tus archivos se conservarán.", "После перезапуска появится список локальных записей. Ваша запись и файлы сохранятся.", "Após reiniciar, a tela de login listará as contas locais. Sua conta e arquivos serão mantidos."),
        AccountLoading => ("正在读取本地账户…", "Loading local accounts…", "ローカルアカウントを読み込み中…", "Caricamento degli account…", "Lokale Konten werden geladen…", "Chargement des comptes locaux…", "Cargando cuentas locales…", "Загрузка локальных записей…", "Carregando contas locais…"),
        AccountEmpty => ("没有可管理的本地账户。", "No local accounts to manage.", "管理できるローカルアカウントがありません。", "Nessun account locale da gestire.", "Keine lokalen Konten verfügbar.", "Aucun compte local à gérer.", "No hay cuentas locales que gestionar.", "Нет локальных записей для управления.", "Nenhuma conta local para gerenciar."),
        AccountLoadError => ("无法读取账户。请重试。", "Could not load accounts. Try again.", "アカウントを読み込めません。再試行してください。", "Impossibile caricare gli account. Riprova.", "Konten konnten nicht geladen werden. Versuche es erneut.", "Impossible de charger les comptes. Réessayez.", "No se pudieron cargar las cuentas. Reinténtalo.", "Не удалось загрузить записи. Повторите попытку.", "Não foi possível carregar as contas. Tente novamente."),
        AccountWorking => ("正在处理", "Working", "処理中", "Operazione in corso", "In Bearbeitung", "Traitement en cours", "En curso", "Выполнение", "Em andamento"),
        AccountApplying => ("正在应用更改…", "Applying changes…", "変更を適用中…", "Applicazione delle modifiche…", "Änderungen werden angewendet…", "Application des modifications…", "Aplicando cambios…", "Применение изменений…", "Aplicando alterações…"),
        AccountMismatch => ("两次输入的密码不一致。", "The passwords do not match.", "パスワードが一致しません。", "Le password non coincidono.", "Die Passwörter stimmen nicht überein.", "Les mots de passe ne correspondent pas.", "Las contraseñas no coinciden.", "Пароли не совпадают.", "As senhas não coincidem."),
        AccountExists => ("此用户名已在使用。", "This username is already in use.", "このユーザー名は既に使われています。", "Questo nome utente è già in uso.", "Dieser Benutzername wird bereits verwendet.", "Ce nom d’utilisateur est déjà utilisé.", "Este nombre de usuario ya está en uso.", "Имя пользователя уже занято.", "Este nome de usuário já está em uso."),
        AccountBadPassword => ("请输入符合要求的密码。", "Enter a password that meets the requirements.", "要件を満たすパスワードを入力してください。", "Inserisci una password valida.", "Gib ein Passwort ein, das die Anforderungen erfüllt.", "Saisissez un mot de passe conforme.", "Introduce una contraseña válida.", "Введите пароль, соответствующий требованиям.", "Insira uma senha que atenda aos requisitos."),
        AccountInvalid => ("请检查填写的账户信息。", "Check the account information you entered.", "入力したアカウント情報を確認してください。", "Controlla i dati inseriti.", "Prüfe die eingegebenen Kontodaten.", "Vérifiez les informations saisies.", "Revisa los datos introducidos.", "Проверьте введённые данные записи.", "Confira os dados informados."),
        AccountDenied => ("未获得此操作的授权。", "Authorization was not granted.", "操作が許可されませんでした。", "Operazione non autorizzata.", "Die Berechtigung wurde nicht erteilt.", "L’autorisation a été refusée.", "No se concedió autorización.", "Разрешение не предоставлено.", "A autorização não foi concedida."),
        AccountStale => ("账户信息已变化，请重新选择。", "The account changed. Select it again.", "アカウント情報が変更されました。選び直してください。", "L’account è cambiato. Selezionalo di nuovo.", "Das Konto wurde geändert. Wähle es erneut aus.", "Le compte a changé. Sélectionnez-le de nouveau.", "La cuenta ha cambiado. Vuelve a seleccionarla.", "Данные записи изменились. Выберите её снова.", "A conta mudou. Selecione-a novamente."),
        AccountFailed => ("无法保存更改。请重试。", "Could not save changes. Try again.", "変更を保存できません。再試行してください。", "Impossibile salvare. Riprova.", "Die Änderungen konnten nicht gespeichert werden. Versuche es erneut.", "Impossible d’enregistrer les changements. Réessayez.", "No se pudieron guardar los cambios. Reinténtalo.", "Не удалось сохранить изменения. Повторите попытку.", "Não foi possível salvar as alterações. Tente novamente."),
        AccountUpdated => ("已保存更改。", "Changes saved.", "変更を保存しました。", "Modifiche salvate.", "Änderungen gespeichert.", "Modifications enregistrées.", "Cambios guardados.", "Изменения сохранены.", "Alterações salvas."),
        AccountDeleted => ("已删除账户，主目录已保留。", "Account deleted. Its home folder was kept.", "アカウントを削除しました。ホームフォルダーは保持されています。", "Account eliminato. La cartella home è stata conservata.", "Konto gelöscht. Der persönliche Ordner bleibt erhalten.", "Compte supprimé. Le dossier personnel est conservé.", "Cuenta eliminada. Se conservó su carpeta personal.", "Запись удалена. Домашняя папка сохранена.", "Conta excluída. A pasta pessoal foi mantida."),
        Accessibility => ("无障碍", "Accessibility", "アクセシビリティ", "Accessibilità", "Barrierefreiheit", "Accessibilité", "Accesibilidad", "Специальные возможности", "Acessibilidade"),
        Vision => ("视觉", "Vision", "視覚", "Vista", "Sehen", "Vision", "Visión", "Зрение", "Visão"),
        TextSize => ("文字大小", "Text size", "文字サイズ", "Dimensione del testo", "Textgröße", "Taille du texte", "Tamaño del texto", "Размер текста", "Tamanho do texto"),
        TextSizeDetail => ("放大系统界面的文字和相关控件", "Enlarge text and related controls in the system interface", "システムの文字と関連する操作部品を拡大", "Ingrandisci il testo e i relativi controlli dell’interfaccia", "Text und zugehörige Bedienelemente der Systemoberfläche vergrößern", "Agrandir le texte et les commandes associées de l’interface", "Amplía el texto y los controles relacionados de la interfaz", "Увеличить текст и связанные элементы интерфейса", "Amplie o texto e os controles relacionados na interface"),
        HighContrast => ("高对比度", "High contrast", "ハイコントラスト", "Contrasto elevato", "Hoher Kontrast", "Contraste élevé", "Contraste alto", "Высокая контрастность", "Alto contraste"),
        HighContrastDetail => ("增强文字、边框和背景的区分", "Increase the contrast between text, borders and backgrounds", "文字、枠線、背景の違いを強調", "Aumenta il contrasto tra testo, bordi e sfondi", "Kontrast zwischen Text, Rahmen und Hintergrund erhöhen", "Renforcer le contraste entre le texte, les contours et les fonds", "Aumenta el contraste entre el texto, los bordes y los fondos", "Усилить различие между текстом, границами и фоном", "Aumente o contraste entre texto, bordas e fundos"),
        AccessibilityMotionDetail => ("减少界面移动，保留淡入淡出", "Reduce interface movement and keep fades", "画面の動きを減らし、フェードを維持", "Riduci i movimenti e mantieni le dissolvenze", "Bewegungen reduzieren und Überblendungen beibehalten", "Réduire les déplacements et conserver les fondus", "Reduce el movimiento y conserva los fundidos", "Уменьшить движение, сохранив плавное появление", "Reduza os movimentos e mantenha as transições suaves"),
        AccessibilityTransparencyDetail => ("以不透明背景显示系统面板", "Show system panels with opaque backgrounds", "システムパネルを不透明な背景で表示", "Mostra i pannelli di sistema con sfondi opachi", "Systembereiche mit undurchsichtigem Hintergrund anzeigen", "Afficher les panneaux système sur des fonds opaques", "Muestra los paneles del sistema con fondos opacos", "Показывать системные панели с непрозрачным фоном", "Mostre os painéis do sistema com fundos opacos"),
        AccessibilityTransparency => ("减少透明度", "Reduce transparency", "透明度を下げる", "Riduci trasparenza", "Transparenz reduzieren", "Réduire la transparence", "Reducir transparencia", "Уменьшить прозрачность", "Reduzir transparência"),
        SwitchOn => ("开启", "On", "オン", "Attivo", "Ein", "Activé", "Activado", "Вкл.", "Ativado"),
        SwitchOff => ("关闭", "Off", "オフ", "Disattivo", "Aus", "Désactivé", "Desactivado", "Выкл.", "Desativado"),
        // ---- shared controls and badges ---------------------------------
        /// A switch, a badge or a row that is on/enabled.
        Enabled => (
            "已启用", "Enabled", "有効", "Attivo", "Aktiviert",
            "Activé", "Activado", "Включено", "Ativado",
        ),
        /// A radio or switch that is on.
        On => (
            "已开启", "On", "オン", "Acceso", "An",
            "Activé", "Activado", "Включено", "Ligado",
        ),
        /// A radio or switch that is off.
        Off => (
            "已关闭", "Off", "オフ", "Spento", "Aus",
            "Désactivé", "Desactivado", "Выключено", "Desligado",
        ),
        /// A network or device link that is up.
        Connected => (
            "已连接", "Connected", "接続済み", "Connesso", "Verbunden",
            "Connecté", "Conectado", "Подключено", "Conectado",
        ),
        /// A link that is down.
        NotConnected => (
            "未连接", "Not connected", "未接続", "Non connesso", "Nicht verbunden",
            "Non connecté", "Sin conexión", "Не подключено", "Não conectado",
        ),
        /// A Bluetooth device that is paired.
        Paired => (
            "已配对", "Paired", "ペア設定済み", "Accoppiato", "Gekoppelt",
            "Appairé", "Emparejado", "Сопряжено", "Pareado",
        ),
        /// A Bluetooth device that is not paired.
        NotPaired => (
            "未配对", "Not paired", "未ペア設定", "Non accoppiato", "Nicht gekoppelt",
            "Non appairé", "Sin emparejar", "Не сопряжено", "Não pareado",
        ),
        /// The language page's static "this is the system default" tag.
        DefaultTag => (
            "默认", "Default", "既定", "Predefinito", "Standard",
            "Par défaut", "Predeterminado", "По умолчанию", "Padrão",
        ),
        /// A feature or value the session cannot provide.
        Unavailable => (
            "不可用", "Unavailable", "利用不可", "Non disponibile", "Nicht verfügbar",
            "Indisponible", "No disponible", "Недоступно", "Indisponível",
        ),
        /// A version or mode the service did not report.
        Unknown => (
            "未知", "Unknown", "不明", "Sconosciuto", "Unbekannt",
            "Inconnu", "Desconocido", "Неизвестно", "Desconhecido",
        ),
        /// The current selection in a candidate list.
        Current => (
            "当前", "Current", "現在", "Attuale", "Aktuell",
            "Actuel", "Actual", "Текущий", "Atual",
        ),
        /// A channel or control that cannot be changed.
        ReadOnly => (
            "只读", "Read-only", "読み取り専用", "Sola lettura", "Schreibgeschützt",
            "Lecture seule", "Solo lectura", "Только чтение", "Somente leitura",
        ),
        /// The sandbox's write scope badge.
        Restricted => (
            "受限", "Restricted", "制限付き", "Limitato", "Eingeschränkt",
            "Restreint", "Restringido", "Ограничено", "Restrito",
        ),
        /// A device that exists but is not wired into the session.
        NotPluggedIn => (
            "未接入", "Not connected", "未接続", "Non collegato", "Nicht angeschlossen",
            "Non connecté", "No conectado", "Не подключено", "Não conectado",
        ),
        /// A muted audio output.
        Muted => (
            "已静音", "Muted", "ミュート", "Muto", "Stumm",
            "Muet", "Silenciado", "Без звука", "Mudo",
        ),
        /// The default audio output's kind.
        SystemOutput => (
            "系统输出", "System output", "システム出力", "Uscita di sistema",
            "Systemausgabe", "Sortie système", "Salida del sistema",
            "Системный выход", "Saída do sistema",
        ),
        /// Start a Wi-Fi or Bluetooth discovery.
        Scan => (
            "扫描", "Scan", "スキャン", "Scansiona", "Suchen",
            "Analyser", "Escanear", "Сканировать", "Procurar",
        ),
        /// End a network or Bluetooth link.
        Disconnect => (
            "断开", "Disconnect", "切断", "Disconnetti", "Trennen",
            "Déconnecter", "Desconectar", "Отключить", "Desconectar",
        ),
        /// Open a network or Bluetooth link.
        Connect => (
            "连接", "Connect", "接続", "Connetti", "Verbinden",
            "Connecter", "Conectar", "Подключить", "Conectar",
        ),
        /// Pair a Bluetooth device.
        Pair => (
            "配对", "Pair", "ペア設定", "Accoppia", "Koppeln",
            "Appairer", "Emparejar", "Сопрячь", "Parear",
        ),
        /// Remove a saved network or Bluetooth pairing.
        Forget => (
            "忘记", "Forget", "削除", "Dimentica", "Entfernen",
            "Oublier", "Olvidar", "Забыть", "Esquecer",
        ),
        /// Open a default-application candidate list.
        Change => (
            "更改", "Change", "変更", "Cambia", "Ändern",
            "Modifier", "Cambiar", "Изменить", "Alterar",
        ),
        /// Close an open candidate list.
        Collapse => (
            "收起", "Collapse", "閉じる", "Chiudi", "Einklappen",
            "Réduire", "Contraer", "Свернуть", "Recolher",
        ),
        /// Send the pending display scale to the compositor.
        Apply => (
            "应用", "Apply", "適用", "Applica", "Anwenden",
            "Appliquer", "Aplicar", "Применить", "Aplicar",
        ),
        /// Install a staged image or the pending Flatpak apps.
        Install => (
            "安装", "Install", "インストール", "Installa", "Installieren",
            "Installer", "Instalar", "Установить", "Instalar",
        ),
        /// Download the next image.
        Download => (
            "下载", "Download", "ダウンロード", "Scarica", "Herunterladen",
            "Télécharger", "Descargar", "Скачать", "Baixar",
        ),
        /// Ask the update service to check.
        CheckUpdates => (
            "检查更新", "Check for updates", "更新を確認", "Verifica aggiornamenti",
            "Nach Updates suchen", "Vérifier les mises à jour",
            "Buscar actualizaciones", "Проверить обновления",
            "Verificar atualizações",
        ),
        /// Roll back to the previous image.
        Rollback => (
            "回滚", "Roll back", "ロールバック", "Ripristina", "Zurückrollen",
            "Revenir", "Revertir", "Откатить", "Reverter",
        ),
        /// Open the licence viewer (disabled until it exists).
        ViewLicenses => (
            "查看许可", "View licences", "ライセンスを表示", "Vedi licenze",
            "Lizenzen ansehen", "Voir les licences", "Ver licencias",
            "Лицензии", "Ver licenças",
        ),
        /// Open the privacy sub-page (disabled until it exists).
        PrivacySettings => (
            "隐私设置", "Privacy settings", "プライバシー設定",
            "Impostazioni privacy", "Datenschutz", "Confidentialité",
            "Privacidad", "Конфиденциальность", "Privacidade",
        ),
        /// A failed action with its error.
        Failed => (
            "失败：{}", "Failed: {}", "失敗：{}", "Non riuscito: {}",
            "Fehlgeschlagen: {}", "Échec : {}", "Error: {}",
            "Ошибка: {}", "Falhou: {}",
        ),

        // ---- appearance --------------------------------------------------
        Theme => (
            "主题", "Theme", "テーマ", "Tema", "Darstellung",
            "Thème", "Tema", "Тема", "Tema",
        ),
        ThemeLight => (
            "浅色", "Light", "ライト", "Chiaro", "Hell",
            "Clair", "Claro", "Светлая", "Claro",
        ),
        ThemeDark => (
            "深色", "Dark", "ダーク", "Scuro", "Dunkel",
            "Sombre", "Oscuro", "Тёмная", "Escuro",
        ),
        ThemeAuto => (
            "跟随系统", "Follow system", "システムに合わせる", "Segui sistema",
            "System folgen", "Suivre le système", "Seguir el sistema",
            "Как в системе", "Seguir o sistema",
        ),
        ThemeFollowSunset => (
            "跟随系统按日落切换", "Follows the system at sunset",
            "日没に合わせてシステムに追従", "Segue il sistema al tramonto",
            "Folgt dem System bei Sonnenuntergang",
            "Suit le système au coucher du soleil",
            "Sigue al sistema al atardecer", "Следует системе на закате",
            "Segue o sistema ao pôr do sol",
        ),
        Accent => (
            "强调色", "Accent colour", "アクセントカラー", "Colore d’accento",
            "Akzentfarbe", "Couleur d’accentuation", "Color de acento",
            "Акцентный цвет", "Cor de destaque",
        ),
        MotionTransparency => (
            "动效与透明度", "Motion and transparency", "モーションと透過",
            "Movimento e trasparenza", "Bewegung und Transparenz",
            "Animation et transparence", "Movimiento y transparencia",
            "Анимация и прозрачность", "Movimento e transparência",
        ),
        DarkMode => (
            "深色模式", "Dark mode", "ダークモード", "Modalità scura",
            "Dunkelmodus", "Mode sombre", "Modo oscuro", "Тёмная тема",
            "Modo escuro",
        ),
        DarkModeDetail => (
            "使用 Studio Dark 调色板。", "Uses the Studio Dark palette.",
            "Studio Dark パレットを使用します。",
            "Usa la tavolozza Studio Dark.",
            "Verwendet die Studio-Dark-Palette.",
            "Utilise la palette Studio Dark.", "Usa la paleta Studio Dark.",
            "Использует палитру Studio Dark.", "Usa a paleta Studio Dark.",
        ),
        ReduceMotion => (
            "减少动效", "Reduce motion", "モーションを減らす", "Riduci movimento",
            "Bewegung reduzieren", "Réduire les animations", "Reducir movimiento",
            "Меньше анимации", "Reduzir movimento",
        ),
        ReduceMotionDetail => (
            "保留透明度变化，移除位移与缩放。",
            "Keeps fades, removes movement and scale.",
            "フェードは残し、移動と拡大を除きます。",
            "Mantiene le dissolvenze, rimuove spostamenti e zoom.",
            "Behält Überblendungen, entfernt Bewegung und Skalierung.",
            "Garde les fondus, retire les déplacements et le zoom.",
            "Mantiene los fundidos y quita desplazamientos y escala.",
            "Оставляет затухание, убирает перемещение и масштаб.",
            "Mantém os fundidos e remove deslocamentos e zoom.",
        ),
        ReduceTransparency => (
            "减少透明", "Reduce transparency", "透過を減らす", "Riduci trasparenza",
            "Transparenz reduzieren", "Réduire la transparence",
            "Reducir transparencia", "Меньше прозрачности", "Reduzir transparência",
        ),
        ReduceTransparencyDetail => (
            "面板使用不透明背景，提升可读性。",
            "Panels use opaque backgrounds for legibility.",
            "パネルを不透明にして読みやすくします。",
            "I pannelli usano sfondi opachi per la leggibilità.",
            "Panels erhalten opake Hintergründe für bessere Lesbarkeit.",
            "Les panneaux utilisent des fonds opaques pour la lisibilité.",
            "Los paneles usan fondos opacos para mejorar la lectura.",
            "Панели становятся непрозрачными для читаемости.",
            "Os painéis usam fundos opacos para melhor leitura.",
        ),

        HideDockOnMaximize => ("最大化时自动隐藏 Dock", "Hide Dock when maximized", "最大化時に Dock を隠す", "Nascondi il Dock con finestre massimizzate", "Dock bei maximierten Fenstern ausblenden", "Masquer le Dock en mode agrandi", "Ocultar el Dock al maximizar", "Скрывать Dock при развёртывании", "Ocultar o Dock ao maximizar"),
        HideDockOnMaximizeDetail => ("指针在屏幕左边缘停留时显示 Dock。", "Pause at the left edge to reveal the Dock.", "画面の左端にポインターを置くと Dock を表示します。", "Sosta sul bordo sinistro per mostrare il Dock.", "Am linken Rand verweilen, um das Dock einzublenden.", "Laissez le pointeur au bord gauche pour afficher le Dock.", "Deja el puntero en el borde izquierdo para mostrar el Dock.", "Задержите указатель у левого края, чтобы открыть Dock.", "Pare no canto esquerdo para mostrar o Dock."),

        // ---- wallpaper ---------------------------------------------------
        DesktopWallpaper => (
            "桌面壁纸", "Desktop wallpaper", "デスクトップ壁紙", "Sfondo del desktop",
            "Desktop-Hintergrund", "Fond d’écran", "Fondo de pantalla",
            "Обои рабочего стола", "Papel de parede",
        ),
        FollowTheme => (
            "跟随主题", "Follow theme", "テーマに合わせる", "Segui tema",
            "Thema folgen", "Suivre le thème", "Seguir el tema", "Как в теме",
            "Seguir o tema",
        ),
        Manual => (
            "手动指定", "Set manually", "手動で指定", "Imposta manualmente",
            "Manuell festlegen", "Définir manuellement",
            "Establecer manualmente", "Вручную", "Definir manualmente",
        ),
        FollowThemeDetail => (
            "深色使用 Studio Dark，浅色使用 Studio Light。",
            "Dark uses Studio Dark, light uses Studio Light.",
            "ダークは Studio Dark、ライトは Studio Light を使用します。",
            "Scuro usa Studio Dark, chiaro usa Studio Light.",
            "Dunkel nutzt Studio Dark, hell Studio Light.",
            "Le sombre utilise Studio Dark, le clair Studio Light.",
            "Oscuro usa Studio Dark, claro usa Studio Light.",
            "Тёмная тема использует Studio Dark, светлая — Studio Light.",
            "O escuro usa Studio Dark, o claro usa Studio Light.",
        ),
        LockWallpaper => (
            "锁屏壁纸", "Lock screen wallpaper", "ロック画面の壁紙",
            "Sfondo della schermata di blocco", "Sperrbildschirm-Hintergrund",
            "Fond d’écran de verrouillage", "Fondo de la pantalla de bloqueo",
            "Обои экрана блокировки", "Papel de parede da tela de bloqueio",
        ),
        SameAsDesktop => (
            "与桌面相同", "Same as desktop", "デスクトップと同じ", "Come il desktop",
            "Wie Desktop", "Identique au bureau", "Igual que el escritorio",
            "Как на рабочем столе", "Igual ao desktop",
        ),
        SameAsDesktopDetail => (
            "锁屏使用当前主题的同一张壁纸。",
            "The lock screen uses the same wallpaper as the current theme.",
            "ロック画面は現在のテーマと同じ壁紙を使います。",
            "La schermata di blocco usa lo stesso sfondo del tema attuale.",
            "Der Sperrbildschirm nutzt dasselbe Hintergrundbild wie das aktuelle Thema.",
            "L’écran de verrouillage utilise le même fond que le thème actuel.",
            "La pantalla de bloqueo usa el mismo fondo que el tema actual.",
            "Экран блокировки использует те же обои, что и текущая тема.",
            "A tela de bloqueio usa o mesmo papel de parede do tema atual.",
        ),
        BlurStrength => (
            "模糊强度", "Blur strength", "ぼかしの強さ", "Intensità sfocatura",
            "Unschärfe", "Intensité du flou", "Intensidad del desenfoque",
            "Сила размытия", "Intensidade do desfoque",
        ),
        BlurStrengthDetail => (
            "锁屏背景轻度模糊，保持内容可读。",
            "The lock background is slightly blurred to keep content readable.",
            "ロック画面の背景を軽くぼかし、内容を読みやすくします。",
            "Lo sfondo di blocco è leggermente sfocato per mantenere leggibile il contenuto.",
            "Der Sperrhintergrund wird leicht unscharf gehalten, damit Inhalte lesbar bleiben.",
            "L’arrière-plan de verrouillage est légèrement flouté pour rester lisible.",
            "El fondo de bloqueo se difumina ligeramente para mantener la lectura.",
            "Фон экрана блокировки слегка размыт для читаемости.",
            "O fundo da tela de bloqueio é levemente desfocado para manter a leitura.",
        ),
        Slight => (
            "轻微", "Slight", "弱め", "Leggera", "Leicht",
            "Léger", "Ligero", "Слегка", "Leve",
        ),

        // ---- lock --------------------------------------------------------
        LockContent => (
            "锁屏内容", "Lock screen content", "ロック画面の内容",
            "Contenuto della schermata di blocco", "Sperrbildschirm-Inhalt",
            "Contenu de l’écran de verrouillage",
            "Contenido de la pantalla de bloqueo",
            "Содержимое экрана блокировки", "Conteúdo da tela de bloqueio",
        ),
        ShowMedia => (
            "显示媒体控制", "Show media controls", "メディア操作を表示",
            "Mostra controlli multimediali", "Mediensteuerung anzeigen",
            "Afficher les commandes média", "Mostrar controles multimedia",
            "Показывать управление медиа", "Mostrar controles de mídia",
        ),
        ShowMediaDetail => (
            "在左下角显示当前播放器。",
            "Shows the current player in the bottom-left corner.",
            "左下に現在のプレーヤーを表示します。",
            "Mostra il lettore attuale in basso a sinistra.",
            "Zeigt den aktuellen Player unten links.",
            "Affiche le lecteur actuel en bas à gauche.",
            "Muestra el reproductor actual en la esquina inferior izquierda.",
            "Показывает текущий проигрыватель в левом нижнем углу.",
            "Mostra o player atual no canto inferior esquerdo.",
        ),
        ShowNotifications => (
            "显示通知摘要", "Show notification summary", "通知の概要を表示",
            "Mostra riepilogo notifiche", "Benachrichtigungsübersicht anzeigen",
            "Afficher le résumé des notifications",
            "Mostrar resumen de notificaciones",
            "Показывать сводку уведомлений", "Mostrar resumo de notificações",
        ),
        ShowNotificationsDetail => (
            "显示解锁后有多少条通知待查看。",
            "Shows how many notifications await after unlocking.",
            "ロック解除後に確認できる通知数を表示します。",
            "Mostra quante notifiche attendono dopo lo sblocco.",
            "Zeigt, wie viele Benachrichtigungen nach dem Entsperren warten.",
            "Indique combien de notifications attendent après le déverrouillage.",
            "Muestra cuántas notificaciones esperan tras desbloquear.",
            "Показывает, сколько уведомлений ждёт после разблокировки.",
            "Mostra quantas notificações aguardam após desbloquear.",
        ),
        MultiUser => (
            "多用户切换", "User switching", "ユーザー切り替え", "Cambio utente",
            "Benutzerwechsel", "Changement d’utilisateur", "Cambio de usuario",
            "Переключение пользователей", "Troca de usuário",
        ),
        MultiUserDetail => (
            "在右下角显示其他本地账户。",
            "Shows other local accounts in the bottom-right corner.",
            "右下に他のローカルアカウントを表示します。",
            "Mostra gli altri account locali in basso a destra.",
            "Zeigt andere lokale Konten unten rechts.",
            "Affiche les autres comptes locaux en bas à droite.",
            "Muestra otras cuentas locales en la esquina inferior derecha.",
            "Показывает другие локальные учётные записи справа внизу.",
            "Mostra outras contas locais no canto inferior direito.",
        ),
        AutoLock => (
            "自动锁定", "Automatic lock", "自動ロック", "Blocco automatico",
            "Automatische Sperre", "Verrouillage automatique", "Bloqueo automático",
            "Автоблокировка", "Bloqueio automático",
        ),
        LockAfterIdle => (
            "无操作后锁定", "Lock after idle", "アイドル後にロック",
            "Blocca dopo inattività", "Nach Leerlauf sperren",
            "Verrouiller après inactivité", "Bloquear tras inactividad",
            "Блокировать после простоя", "Bloquear após inatividade",
        ),
        LockAfterIdleDetail => (
            "与屏幕空白时间一致；在「电源」页设置。",
            "Matches the blank timer; set it on the Power page.",
            "画面消灯時間に合わせます。「電源」ページで設定します。",
            "Corrisponde al tempo di spegnimento; impostalo in «Alimentazione».",
            "Entspricht dem Bildschirm-Timeout; auf der Seite „Energie“ einstellen.",
            "Correspond à la mise en veille de l’écran ; réglez-la dans « Alimentation ».",
            "Coincide con el apagado de pantalla; se ajusta en «Energía».",
            "Совпадает с таймером гашения; настраивается на странице «Питание».",
            "Corresponde ao desligamento da tela; ajuste em “Energia”.",
        ),
        PowerPageLink => (
            "电源页 →", "Power page →", "電源ページ →", "Pagina Alimentazione →",
            "Seite „Energie“ →", "Page Alimentation →", "Página Energía →",
            "Страница «Питание» →", "Página Energia →",
        ),

        // ---- language page ----------------------------------------------
        /// The delivered subtitle, which differs from the shared
        /// `TextKey::PageLanguageSubtitle`.
        LanguageSubtitle => (
            "界面语言与区域格式；切换后立即生效，重新登录后保持。",
            "Interface language and regional formats; changes apply immediately and persist after signing in again.",
            "インターフェースの言語と地域形式。切り替えるとすぐに反映され、再ログイン後も保持されます。",
            "Lingua dell’interfaccia e formati regionali; le modifiche hanno effetto immediato e restano dopo il nuovo accesso.",
            "Sprache der Oberfläche und regionale Formate; Änderungen gelten sofort und bleiben nach der nächsten Anmeldung.",
            "Langue de l’interface et formats régionaux ; les changements s’appliquent immédiatement et persistent après reconnexion.",
            "Idioma de la interfaz y formatos regionales; los cambios se aplican al instante y se mantienen al volver a iniciar sesión.",
            "Язык интерфейса и региональные форматы; изменения применяются сразу и сохраняются после повторного входа.",
            "Idioma da interface e formatos regionais; as mudanças valem na hora e permanecem após entrar novamente.",
        ),
        LanguageCardTitle => (
            "界面语言", "Interface language", "インターフェースの言語",
            "Lingua dell’interfaccia", "Oberflächensprache",
            "Langue de l’interface", "Idioma de la interfaz",
            "Язык интерфейса", "Idioma da interface",
        ),
        LanguageCardSummary => (
            "9 种 · 默认简体中文", "9 languages · Simplified Chinese default",
            "9 言語 · 既定は簡体字中国語", "9 lingue · predefinito cinese semplificato",
            "9 Sprachen · Standard Chinesisch (vereinfacht)",
            "9 langues · chinois simplifié par défaut",
            "9 idiomas · chino simplificado predeterminado",
            "9 языков · по умолчанию китайский (упрощённый)",
            "9 idiomas · chinês simplificado padrão",
        ),
        /// The delivered `.lhint`. `**...**` marks the bold phrase and
        /// `` `...` `` the monospace path; the language page renders both.
        LanguageHint => (
            "1.0 支持以上 9 种语言，**不含韩语**：随交付字体 Noto Sans SC 不含谚文，详见 `docs/localization.md`。日期与周起始跟随所选语言。",
            "1.0 supports the nine languages above, **not Korean**: the shipped Noto Sans SC font has no Hangul; see `docs/localization.md`. Dates and week start follow the chosen language.",
            "1.0 は上記 9 言語に対応し、**韓国語は含みません**。同梱の Noto Sans SC にハングルがないためです。詳細は `docs/localization.md` を参照。日付と週の開始も選択した言語に従います。",
            "La 1.0 supporta le nove lingue qui sopra, **non il coreano**: il font Noto Sans SC fornito non include l’hangul; vedi `docs/localization.md`. Date e inizio settimana seguono la lingua scelta.",
            "1.0 unterstützt die neun Sprachen oben, **kein Koreanisch**: Die mitgelieferte Schrift Noto Sans SC enthält kein Hangeul; siehe `docs/localization.md`. Datum und Wochenbeginn folgen der gewählten Sprache.",
            "La 1.0 prend en charge les neuf langues ci-dessus, **pas le coréen** : la police Noto Sans SC fournie n’inclut pas le hangul ; voir `docs/localization.md`. Les dates et le début de semaine suivent la langue choisie.",
            "La 1.0 admite los nueve idiomas anteriores, **no coreano**: la fuente Noto Sans SC incluida no tiene hangul; consulta `docs/localization.md`. Las fechas y el inicio de semana siguen el idioma elegido.",
            "1.0 поддерживает девять языков выше, **кроме корейского**: в поставляемом шрифте Noto Sans SC нет хангыля; см. `docs/localization.md`. Даты и начало недели следуют выбранному языку.",
            "A 1.0 oferece os nove idiomas acima, **sem coreano**: a fonte Noto Sans SC incluída não tem hangul; veja `docs/localization.md`. Datas e início da semana seguem o idioma escolhido.",
        ),

        // ---- display -----------------------------------------------------
        Displays => (
            "显示器", "Displays", "ディスプレイ", "Schermi", "Bildschirme",
            "Écrans", "Pantallas", "Дисплеи", "Telas",
        ),
        NoOutputs => (
            "未检测到输出", "No output detected", "出力が見つかりません",
            "Nessuna uscita rilevata", "Kein Ausgang gefunden",
            "Aucune sortie détectée", "No se detecta salida",
            "Выходы не найдены", "Nenhuma saída detectada",
        ),
        /// A compositor output that did not publish a name.
        OutputFallback => (
            "输出 {}", "Output {}", "出力 {}", "Uscita {}", "Ausgang {}",
            "Sortie {}", "Salida {}", "Выход {}", "Saída {}",
        ),
        /// A display's live mode: current width, height and refresh rate.
        CurrentMode => (
            "当前 {} × {} · {}", "Current {} × {} · {}", "現在 {} × {} · {}",
            "Attuale {} × {} · {}", "Aktuell {} × {} · {}",
            "Actuel {} × {} · {}", "Actual {} × {} · {}",
            "Текущий {} × {} · {}", "Atual {} × {} · {}",
        ),
        NoMode => (
            "合成器没有通告模式。", "The compositor announced no mode.",
            "コンポジターがモードを通知していません。",
            "Il compositore non ha annunciato alcun modo.",
            "Der Compositor hat keinen Modus gemeldet.",
            "Le compositeur n’a annoncé aucun mode.",
            "El compositor no anunció ningún modo.",
            "Композитор не сообщил режим.", "O compositor não anunciou nenhum modo.",
        ),
        ResolutionUnavailable => (
            "此显示器只有一种可用分辨率。", "This display has only one available resolution.", "このディスプレイで使える解像度は1つです。", "Questo schermo ha una sola risoluzione disponibile.", "Für diesen Bildschirm ist nur eine Auflösung verfügbar.", "Une seule résolution est disponible pour cet écran.", "Esta pantalla solo tiene una resolución disponible.", "Для этого экрана доступно только одно разрешение.", "Esta tela só tem uma resolução disponível."
        ),
        ResolutionFailed => (
            "无法切换分辨率，已保留当前设置。", "Could not change the resolution. The current setting was kept.", "解像度を変更できませんでした。現在の設定を保持しました。", "Impossibile cambiare la risoluzione. L’impostazione attuale è stata mantenuta.", "Die Auflösung konnte nicht geändert werden. Die aktuelle Einstellung bleibt erhalten.", "Impossible de changer la résolution. Le réglage actuel a été conservé.", "No se pudo cambiar la resolución. Se conservó el ajuste actual.", "Не удалось изменить разрешение. Текущая настройка сохранена.", "Não foi possível mudar a resolução. A configuração atual foi mantida."
        ),
        FullscreenVrr => (
            "全屏可变刷新率", "Fullscreen variable refresh rate", "全画面時の可変リフレッシュレート",
            "Frequenza variabile a schermo intero", "Variable Bildrate im Vollbild", "Fréquence variable en plein écran",
            "Frecuencia variable en pantalla completa", "Переменная частота в полноэкранном режиме", "Taxa variável em tela cheia",
        ),
        FullscreenVrrDetail => (
            "仅在显示器和驱动支持时启用。", "Requires support from the display and driver.", "ディスプレイとドライバーの対応が必要です。",
            "Richiede il supporto dello schermo e del driver.", "Erfordert Unterstützung durch Bildschirm und Treiber.", "Nécessite un écran et un pilote compatibles.",
            "Requiere una pantalla y un controlador compatibles.", "Требуется поддержка дисплеем и драйвером.", "Requer suporte da tela e do driver.",
        ),
        Resolution => (
            "分辨率", "Resolution", "解像度", "Risoluzione", "Auflösung",
            "Résolution", "Resolución", "Разрешение", "Resolução",
        ),
        Scale => (
            "缩放", "Scale", "拡大縮小", "Scala", "Skalierung",
            "Échelle", "Escala", "Масштаб", "Escala",
        ),
        ScaleDetail => (
            "适用于高 DPI 显示器。", "For high-DPI displays.",
            "高 DPI ディスプレイ向けです。", "Per display ad alta densità.",
            "Für High-DPI-Bildschirme.", "Pour les écrans à haute densité.",
            "Para pantallas de alta densidad.",
            "Для дисплеев с высокой плотностью.",
            "Para telas de alta densidade.",
        ),
        Orientation => (
            "方向", "Orientation", "向き", "Orientamento", "Ausrichtung",
            "Orientation", "Orientación", "Ориентация", "Orientação",
        ),
        OrientationDetail => (
            "横向 / 纵向 / 翻转。", "Landscape / portrait / flipped.",
            "横向き / 縦向き / 反転。", "Orizzontale / verticale / capovolto.",
            "Quer / hoch / gedreht.", "Paysage / portrait / inversé.",
            "Horizontal / vertical / invertido.",
            "Альбомная / портретная / перевёрнутая.",
            "Paisagem / retrato / invertido.",
        ),
        Landscape => (
            "横向", "Landscape", "横向き", "Orizzontale", "Querformat",
            "Paysage", "Horizontal", "Альбомная", "Paisagem",
        ),
        HdrDetail => (
            "当前输出不支持 HDR。", "The current output does not support HDR.",
            "現在の出力は HDR に対応していません。",
            "L’uscita attuale non supporta HDR.",
            "Der aktuelle Ausgang unterstützt kein HDR.",
            "La sortie actuelle ne prend pas en charge le HDR.",
            "La salida actual no admite HDR.",
            "Текущий выход не поддерживает HDR.",
            "A saída atual não oferece HDR.",
        ),
        ApplyToPrimary => (
            "立即应用到主输出。", "Applied to the primary output immediately.",
            "メイン出力にすぐ適用します。",
            "Applicato subito all’uscita principale.",
            "Wird sofort auf den Hauptausgang angewendet.",
            "Appliqué immédiatement à la sortie principale.",
            "Se aplica al instante a la salida principal.",
            "Сразу применяется к основному выходу.",
            "Aplicado imediatamente à saída principal.",
        ),
        AppliedScale => (
            "已应用 {}x 到 {}。", "Applied {}x to {}.",
            "{}x を {} に適用しました。", "Applicato {}x a {}.",
            "{}x auf {} angewendet.", "{}x appliqué à {}.",
            "{}x aplicado a {}.", "{}x применён к {}.", "{}x aplicado em {}.",
        ),
        NoPointerDevice => (
            "此会话没有可配置的指针设备。",
            "No configurable pointer device in this session.",
            "このセッションに設定可能なポインティングデバイスはありません。",
            "Nessun dispositivo di puntamento configurabile in questa sessione.",
            "Kein konfigurierbares Zeigegerät in dieser Sitzung.",
            "Aucun périphérique de pointage configurable dans cette session.",
            "No hay ningún dispositivo de puntero configurable en esta sesión.",
            "В этом сеансе нет настраиваемого указывающего устройства.",
            "Nenhum dispositivo apontador configurável nesta sessão.",
        ),
        AppliedPointer => (
            "已应用到 {} 个指针设备。", "Applied to {} pointer devices.",
            "{} 台のポインティングデバイスに適用しました。",
            "Applicato a {} dispositivi di puntamento.",
            "Auf {} Zeigegeräte angewendet.",
            "Appliqué à {} périphériques de pointage.",
            "Aplicado a {} dispositivos de puntero.",
            "Применено к {} указывающим устройствам.",
            "Aplicado a {} dispositivos apontadores.",
        ),

        // ---- network -----------------------------------------------------
        WifiDetail => (
            "扫描并连接无线网络。", "Scan for and join wireless networks.",
            "ワイヤレスネットワークをスキャンして接続します。",
            "Cerca e connetti reti wireless.",
            "Drahtlosnetzwerke suchen und verbinden.",
            "Rechercher et connecter des réseaux sans fil.",
            "Busca y conecta redes inalámbricas.",
            "Поиск и подключение к беспроводным сетям.",
            "Procurar e conectar redes sem fio.",
        ),
        NetworkManagerUnavailable => (
            "NetworkManager 不可用", "NetworkManager unavailable",
            "NetworkManager を利用できません", "NetworkManager non disponibile",
            "NetworkManager nicht verfügbar", "NetworkManager indisponible",
            "NetworkManager no disponible", "NetworkManager недоступен",
            "NetworkManager indisponível",
        ),
        /// A localized summary shown instead of the raw D-Bus error.
        NetworkServiceDetail => (
            "无法连接 NetworkManager；请确认系统总线与服务正在运行。",
            "Could not reach NetworkManager; check that the system bus and service are running.",
            "NetworkManager に接続できません。システムバスとサービスが動作しているか確認してください。",
            "Impossibile raggiungere NetworkManager; controlla che il bus di sistema e il servizio siano attivi.",
            "NetworkManager ist nicht erreichbar; prüfe, ob Systembus und Dienst laufen.",
            "Impossible de joindre NetworkManager ; vérifiez que le bus système et le service sont actifs.",
            "No se puede contactar con NetworkManager; comprueba que el bus del sistema y el servicio estén activos.",
            "Не удалось связаться с NetworkManager; проверьте системную шину и службу.",
            "Não foi possível contatar o NetworkManager; verifique o barramento do sistema e o serviço.",
        ),
        NoNetworkDevices => (
            "没有找到网络设备", "No network devices found",
            "ネットワークデバイスが見つかりません",
            "Nessun dispositivo di rete trovato",
            "Keine Netzwerkgeräte gefunden",
            "Aucun périphérique réseau trouvé",
            "No se encontraron dispositivos de red",
            "Сетевые устройства не найдены",
            "Nenhum dispositivo de rede encontrado",
        ),
        NoNetworkDevicesDetail => (
            "检查网卡驱动，或确认 NetworkManager 正在运行。",
            "Check the adapter driver, or make sure NetworkManager is running.",
            "ネットワークアダプターのドライバーを確認するか、NetworkManager が動作しているか確認してください。",
            "Controlla il driver della scheda o che NetworkManager sia attivo.",
            "Prüfe den Adaptertreiber oder ob NetworkManager läuft.",
            "Vérifiez le pilote de la carte ou que NetworkManager est actif.",
            "Comprueba el controlador de la tarjeta o que NetworkManager esté activo.",
            "Проверьте драйвер адаптера или работу NetworkManager.",
            "Verifique o driver da placa ou se o NetworkManager está em execução.",
        ),
        NearbyNetworks => (
            "附近的网络", "Nearby networks", "近くのネットワーク",
            "Reti vicine", "Netzwerke in der Nähe", "Réseaux à proximité",
            "Redes cercanas", "Сети поблизости", "Redes próximas",
        ),
        /// The scan list's count line: found total, then how many are shown.
        NetworkCount => (
            "共 {} 个 · 显示前 {} 个", "{} found · showing first {}",
            "{} 件 · 先頭 {} 件を表示", "{} trovate · mostrate le prime {}",
            "{} gefunden · erste {} sichtbar", "{} trouvés · premiers {} affichés",
            "{} encontradas · mostrando las primeras {}",
            "Найдено {} · показаны первые {}", "{} encontradas · exibindo as primeiras {}",
        ),
        /// The same count when every found network fits the list.
        NetworkCountShort => (
            "共 {} 个", "{} found", "{} 件", "{} trovate", "{} gefunden",
            "{} trouvés", "{} encontradas", "Найдено {}", "{} encontradas",
        ),
        ScanEmptyTitle => (
            "还没有扫描到网络", "No networks scanned yet",
            "まだネットワークをスキャンしていません",
            "Nessuna rete ancora scansionata",
            "Noch keine Netzwerke gefunden",
            "Aucun réseau analysé pour l’instant",
            "Aún no se han escaneado redes", "Сети ещё не найдены",
            "Nenhuma rede encontrada ainda",
        ),
        ScanEmptyDetail => (
            "点击「扫描」查找附近的接入点。",
            "Choose Scan to look for nearby access points.",
            "「スキャン」を押して近くのアクセスポイントを探します。",
            "Premi «Scansiona» per cercare access point vicini.",
            "Wähle „Suchen“, um nahe Zugangspunkte zu finden.",
            "Choisissez « Analyser » pour chercher des points d’accès proches.",
            "Elige «Escanear» para buscar puntos de acceso cercanos.",
            "Нажмите «Сканировать», чтобы найти точки доступа.",
            "Escolha “Procurar” para localizar pontos de acesso próximos.",
        ),
        PasswordFor => (
            "{} 的密码", "Password for {}", "{} のパスワード", "Password per {}",
            "Passwort für {}", "Mot de passe pour {}", "Contraseña de {}",
            "Пароль для {}", "Senha de {}",
        ),
        PasswordPlaceholder => (
            "密码", "Password", "パスワード", "Password", "Passwort",
            "Mot de passe", "Contraseña", "Пароль", "Senha",
        ),
        NetworkDeniedNote => (
            "应用默认没有网络；在「权限」页按应用授予。",
            "Apps have no network by default; grant it per app on the Permissions page.",
            "アプリは既定でネットワークに接続できません。「権限」ページでアプリごとに許可します。",
            "Le app non hanno rete per impostazione predefinita; concedila per app nella pagina «Permessi».",
            "Apps haben standardmäßig kein Netzwerk; erteile es pro App auf der Seite „Berechtigungen“.",
            "Les applications n’ont pas de réseau par défaut ; accordez-le par application dans « Autorisations ».",
            "Las aplicaciones no tienen red por defecto; concédela por aplicación en «Permisos».",
            "У приложений нет сети по умолчанию; выдайте её по приложению на странице «Разрешения».",
            "Apps não têm rede por padrão; conceda por app em “Permissões”.",
        ),
        NoWifiDevice => (
            "没有 Wi-Fi 设备", "No Wi-Fi device", "Wi-Fi デバイスがありません",
            "Nessun dispositivo Wi-Fi", "Kein Wi-Fi-Gerät",
            "Aucun périphérique Wi-Fi", "No hay dispositivo Wi-Fi",
            "Нет устройства Wi-Fi", "Nenhum dispositivo Wi-Fi",
        ),
        /// A scan result: networks found, then elapsed milliseconds.
        ScanResult => (
            "已扫描到 {} 个网络 · 用时 {} ms", "Scanned {} networks in {} ms",
            "{} 件のネットワークをスキャンしました · {} ms",
            "Scansionate {} reti in {} ms", "{} Netzwerke in {} ms gescannt",
            "{} réseaux analysés en {} ms", "{} redes escaneadas en {} ms",
            "Просканировано сетей: {} за {} мс", "{} redes escaneadas em {} ms",
        ),
        ScanFailed => (
            "扫描失败：{}", "Scan failed: {}", "スキャンに失敗しました：{}",
            "Scansione non riuscita: {}", "Suche fehlgeschlagen: {}",
            "Échec de l’analyse : {}", "Error al escanear: {}",
            "Ошибка сканирования: {}", "Falha ao procurar: {}",
        ),
        NotInLastScan => (
            "{} 不在上次扫描结果中", "{} is not in the last scan",
            "{} は前回のスキャン結果にありません",
            "{} non è nell’ultima scansione",
            "{} ist nicht im letzten Scan",
            "{} n’est pas dans la dernière analyse",
            "{} no está en el último escaneo",
            "{} отсутствует в последнем сканировании",
            "{} não está na última varredura",
        ),
        EnterPasswordFor => (
            "请输入 {} 的密码", "Enter the password for {}",
            "{} のパスワードを入力してください",
            "Inserisci la password per {}",
            "Passwort für {} eingeben",
            "Saisissez le mot de passe pour {}",
            "Introduce la contraseña de {}",
            "Введите пароль для {}", "Digite a senha de {}",
        ),
        ConnectingTo => (
            "正在连接 {}…", "Connecting to {}…", "{} に接続しています…",
            "Connessione a {}…", "Verbinde mit {}…", "Connexion à {}…",
            "Conectando a {}…", "Подключение к {}…", "Conectando a {}…",
        ),
        CouldNotJoin => (
            "无法连接 {}：{}", "Could not join {}: {}",
            "{} に接続できませんでした：{}", "Impossibile connettersi a {}: {}",
            "Verbindung mit {} fehlgeschlagen: {}",
            "Impossible de se connecter à {} : {}",
            "No se pudo conectar a {}: {}", "Не удалось подключиться к {}: {}",
            "Não foi possível conectar a {}: {}",
        ),
        Disconnected => (
            "已断开连接", "Disconnected", "切断しました", "Disconnesso",
            "Getrennt", "Déconnecté", "Desconectado", "Отключено", "Desconectado",
        ),
        DisconnectFailed => (
            "断开失败：{}", "Disconnect failed: {}", "切断に失敗しました：{}",
            "Disconnessione non riuscita: {}", "Trennen fehlgeschlagen: {}",
            "Échec de la déconnexion : {}", "Error al desconectar: {}",
            "Ошибка отключения: {}", "Falha ao desconectar: {}",
        ),
        WifiOffMessage => (
            "Wi-Fi 已关闭", "Wi-Fi off", "Wi-Fi をオフにしました", "Wi-Fi spento",
            "Wi-Fi aus", "Wi-Fi désactivé", "Wi-Fi desactivado",
            "Wi-Fi выключен", "Wi-Fi desligado",
        ),
        WifiOnMessage => (
            "Wi-Fi 已开启", "Wi-Fi on", "Wi-Fi をオンにしました", "Wi-Fi acceso",
            "Wi-Fi an", "Wi-Fi activé", "Wi-Fi activado", "Wi-Fi включён",
            "Wi-Fi ligado",
        ),
        CouldNotSwitchWifi => (
            "无法切换 Wi-Fi：{}", "Could not switch Wi-Fi: {}",
            "Wi-Fi を切り替えられませんでした：{}",
            "Impossibile cambiare Wi-Fi: {}",
            "Wi-Fi konnte nicht umgeschaltet werden: {}",
            "Impossible de basculer le Wi-Fi : {}",
            "No se pudo cambiar el Wi-Fi: {}",
            "Не удалось переключить Wi-Fi: {}",
            "Não foi possível alternar o Wi-Fi: {}",
        ),
        NoSavedNetwork => (
            "没有名为 {} 的已保存网络", "No saved network named {}",
            "{} という保存済みネットワークはありません",
            "Nessuna rete salvata chiamata {}",
            "Kein gespeichertes Netzwerk namens {}",
            "Aucun réseau enregistré nommé {}",
            "No hay ninguna red guardada llamada {}",
            "Нет сохранённой сети с именем {}",
            "Nenhuma rede salva chamada {}",
        ),
        ForgotNetwork => (
            "已忘记 {}（{} 个配置）", "Removed {} ({} saved profiles)",
            "{} を削除しました（{} 件のプロファイル）",
            "Rimosso {} ({} profili salvati)",
            "{} entfernt ({} gespeicherte Profile)",
            "{} supprimé ({} profils enregistrés)",
            "Se eliminó {} ({} perfiles guardados)",
            "{} удалён ({} сохранённых профилей)",
            "{} removido ({} perfis salvos)",
        ),
        CouldNotForget => (
            "无法忘记 {}：{}", "Could not forget {}: {}",
            "{} を削除できませんでした：{}",
            "Impossibile rimuovere {}: {}",
            "{} konnte nicht entfernt werden: {}",
            "Impossible d’oublier {} : {}",
            "No se pudo olvidar {}: {}",
            "Не удалось удалить {}: {}",
            "Não foi possível esquecer {}: {}",
        ),
        /// A wired network device.
        NetWired => (
            "有线", "Wired", "有線", "Cablata", "Kabel",
            "Filaire", "Cable", "Проводная", "Cabo",
        ),
        /// A network device that is neither Wi-Fi nor wired.
        NetOther => (
            "其他", "Other", "その他", "Altro", "Sonstige",
            "Autre", "Otro", "Другое", "Outro",
        ),
        /// A network device NetworkManager does not manage.
        StateUnmanaged => (
            "未托管", "Unmanaged", "未管理", "Non gestito", "Nicht verwaltet",
            "Non géré", "No gestionado", "Не управляется", "Não gerenciado",
        ),
        /// A network device that is dialling in.
        StateConnecting => (
            "正在连接", "Connecting", "接続中", "Connessione", "Verbinde",
            "Connexion", "Conectando", "Подключение", "Conectando",
        ),
        /// A network device that is dropping its link.
        StateDisconnecting => (
            "正在断开", "Disconnecting", "切断中", "Disconnessione", "Trenne",
            "Déconnexion", "Desconectando", "Отключение", "Desconectando",
        ),
        /// A network device whose last operation failed.
        StateFailed => (
            "失败", "Failed", "失敗", "Non riuscito", "Fehlgeschlagen",
            "Échec", "Error", "Ошибка", "Falhou",
        ),
        /// An Wi-Fi network with no encryption.
        SecOpen => (
            "开放", "Open", "オープン", "Aperta", "Offen",
            "Ouverte", "Abierta", "Открытая", "Aberta",
        ),
        /// A WPA-Enterprise Wi-Fi network.
        SecEnterprise => (
            "企业", "Enterprise", "エンタープライズ", "Aziendale",
            "Unternehmen", "Entreprise", "Empresa", "Корпоративная",
            "Corporativa",
        ),

        // ---- bluetooth ---------------------------------------------------
        Adapter => (
            "适配器", "Adapter", "アダプター", "Adattatore", "Adapter",
            "Adaptateur", "Adaptador", "Адаптер", "Adaptador",
        ),
        BluetoothLabel => (
            "蓝牙", "Bluetooth", "Bluetooth", "Bluetooth", "Bluetooth",
            "Bluetooth", "Bluetooth", "Bluetooth", "Bluetooth",
        ),
        /// An adapter's own row: its detail, then its discoverable name.
        DiscoverableAs => (
            "{} · 可被发现为 aurora", "{} · discoverable as aurora",
            "{} · aurora として検出可能", "{} · rilevabile come aurora",
            "{} · als aurora sichtbar", "{} · visible en tant qu’aurora",
            "{} · visible como aurora", "{} · виден как aurora",
            "{} · visível como aurora",
        ),
        NoAdapterFound => (
            "这台机器上没有找到蓝牙适配器。",
            "No Bluetooth adapter was found on this machine.",
            "このマシンには Bluetooth アダプターがありません。",
            "Nessun adattatore Bluetooth trovato su questa macchina.",
            "Auf diesem Rechner wurde kein Bluetooth-Adapter gefunden.",
            "Aucun adaptateur Bluetooth trouvé sur cette machine.",
            "No se encontró ningún adaptador Bluetooth en este equipo.",
            "На этом компьютере не найден адаптер Bluetooth.",
            "Nenhum adaptador Bluetooth encontrado nesta máquina.",
        ),
        /// A localized summary shown instead of aurora-bt's raw stderr.
        BluetoothServiceDetail => (
            "无法连接 BlueZ；请确认系统总线与蓝牙服务正在运行。",
            "Could not reach BlueZ; check that the system bus and Bluetooth service are running.",
            "BlueZ に接続できません。システムバスと Bluetooth サービスが動作しているか確認してください。",
            "Impossibile raggiungere BlueZ; controlla che il bus di sistema e il servizio Bluetooth siano attivi.",
            "BlueZ ist nicht erreichbar; prüfe, ob Systembus und Bluetooth-Dienst laufen.",
            "Impossible de joindre BlueZ ; vérifiez que le bus système et le service Bluetooth sont actifs.",
            "No se puede contactar con BlueZ; comprueba que el bus del sistema y el servicio Bluetooth estén activos.",
            "Не удалось связаться с BlueZ; проверьте системную шину и службу Bluetooth.",
            "Não foi possível contatar o BlueZ; verifique o barramento do sistema e o serviço Bluetooth.",
        ),
        NoDevicesNearby => (
            "附近没有设备", "No devices nearby", "近くにデバイスがありません",
            "Nessun dispositivo nelle vicinanze", "Keine Geräte in der Nähe",
            "Aucun appareil à proximité", "No hay dispositivos cerca",
            "Устройства поблизости не найдены", "Nenhum dispositivo por perto",
        ),
        PutInPairingMode => (
            "让设备进入配对模式，然后点击「扫描」。",
            "Put the device in pairing mode, then choose Scan.",
            "デバイスをペア設定モードにしてから「スキャン」を押してください。",
            "Metti il dispositivo in modalità accoppiamento, poi premi «Scansiona».",
            "Versetze das Gerät in den Kopplungsmodus und wähle „Suchen“.",
            "Mettez l’appareil en mode appairage, puis choisissez « Analyser ».",
            "Pon el dispositivo en modo emparejamiento y elige «Escanear».",
            "Переведите устройство в режим сопряжения и нажмите «Сканировать».",
            "Coloque o dispositivo em modo de pareamento e escolha “Procurar”.",
        ),
        TurnOnBluetooth => (
            "打开蓝牙后才能看到设备。", "Turn on Bluetooth to see devices.",
            "デバイスを表示するには Bluetooth をオンにしてください。",
            "Attiva il Bluetooth per vedere i dispositivi.",
            "Schalte Bluetooth ein, um Geräte zu sehen.",
            "Activez le Bluetooth pour voir les appareils.",
            "Activa el Bluetooth para ver dispositivos.",
            "Включите Bluetooth, чтобы увидеть устройства.",
            "Ligue o Bluetooth para ver dispositivos.",
        ),
        PairedAutoConnectNote => (
            "已配对的音频设备会自动连接；其他设备各自保留状态。",
            "Paired audio devices connect automatically; other devices keep their own state.",
            "ペア設定済みのオーディオ機器は自動接続し、その他の機器は個別に状態を保ちます。",
            "I dispositivi audio accoppiati si connettono da soli; gli altri mantengono il proprio stato.",
            "Gekoppelte Audiogeräte verbinden sich automatisch; andere Geräte behalten ihren Zustand.",
            "Les appareils audio appairés se connectent automatiquement ; les autres gardent leur état.",
            "Los dispositivos de audio emparejados se conectan solos; los demás conservan su estado.",
            "Сопряжённые аудиоустройства подключаются автоматически; остальные сохраняют своё состояние.",
            "Dispositivos de áudio pareados conectam automaticamente; os demais mantêm o próprio estado.",
        ),
        NoAdapterDetected => (
            "未检测到适配器", "No adapter detected", "アダプターが見つかりません",
            "Nessun adattatore rilevato", "Kein Adapter gefunden",
            "Aucun adaptateur détecté", "No se detecta adaptador",
            "Адаптер не найден", "Nenhum adaptador detectado",
        ),
        ScanningDevices => (
            "正在扫描设备…", "Scanning for devices…", "デバイスをスキャンしています…",
            "Scansione dispositivi…", "Suche nach Geräten…",
            "Recherche d’appareils…", "Buscando dispositivos…",
            "Поиск устройств…", "Procurando dispositivos…",
        ),
        /// The short state word in an adapter's detail line.
        Scanning => (
            "扫描中", "Scanning", "スキャン中", "Scansione", "Suche läuft",
            "Analyse", "Buscando", "Сканирование", "Procurando",
        ),
        /// A Bluetooth device that is known but neither connected nor paired.
        AvailableDevice => (
            "可连接", "Available", "接続可能", "Disponibile", "Verfügbar",
            "Disponible", "Disponible", "Доступно", "Disponível",
        ),
        BtHeadset => (
            "耳麦", "Headset", "ヘッドセット", "Cuffie con microfono", "Headset",
            "Casque-micro", "Auriculares con micrófono", "Гарнитура", "Headset",
        ),
        BtHeadphones => (
            "耳机", "Headphones", "ヘッドホン", "Cuffie", "Kopfhörer",
            "Casque", "Auriculares", "Наушники", "Fones",
        ),
        BtSpeaker => (
            "扬声器", "Speaker", "スピーカー", "Altoparlante", "Lautsprecher",
            "Enceinte", "Altavoz", "Динамики", "Alto-falante",
        ),
        BtKeyboard => (
            "键盘", "Keyboard", "キーボード", "Tastiera", "Tastatur",
            "Clavier", "Teclado", "Клавиатура", "Teclado",
        ),
        BtMouse => (
            "鼠标", "Mouse", "マウス", "Mouse", "Maus",
            "Souris", "Ratón", "Мышь", "Mouse",
        ),
        BtGamepad => (
            "游戏手柄", "Gamepad", "ゲームパッド", "Gamepad", "Gamepad",
            "Manette", "Mando", "Геймпад", "Gamepad",
        ),
        BtPhone => (
            "手机", "Phone", "スマートフォン", "Telefono", "Telefon",
            "Téléphone", "Teléfono", "Телефон", "Telefone",
        ),
        BtComputer => (
            "电脑", "Computer", "コンピューター", "Computer", "Computer",
            "Ordinateur", "Ordenador", "Компьютер", "Computador",
        ),
        BtPrinter => (
            "打印机", "Printer", "プリンター", "Stampante", "Drucker",
            "Imprimante", "Impresora", "Принтер", "Impressora",
        ),
        BtCamera => (
            "相机", "Camera", "カメラ", "Fotocamera", "Kamera",
            "Appareil photo", "Cámara", "Камера", "Câmera",
        ),
        BtMediaPlayer => (
            "媒体播放器", "Media player", "メディアプレーヤー",
            "Lettore multimediale", "Medienplayer", "Lecteur multimédia",
            "Reproductor multimedia", "Медиаплеер", "Player de mídia",
        ),
        BtOther => (
            "设备", "Device", "デバイス", "Dispositivo", "Gerät",
            "Appareil", "Dispositivo", "Устройство", "Dispositivo",
        ),

        // ---- pointer -----------------------------------------------------
        PointerSpeed => (
            "指针速度", "Pointer speed", "ポインターの速度", "Velocità del puntatore",
            "Zeigergeschwindigkeit", "Vitesse du pointeur", "Velocidad del puntero",
            "Скорость указателя", "Velocidade do ponteiro",
        ),
        Acceleration => (
            "加速度", "Acceleration", "加速", "Accelerazione", "Beschleunigung",
            "Accélération", "Aceleración", "Ускорение", "Aceleração",
        ),
        AccelerationAdaptiveDetail => (
            "Adaptive 为最常见的鼠标响应。",
            "Adaptive is the most common mouse response.",
            "Adaptive は最も一般的なマウス応答です。",
            "Adaptive è la risposta più comune del mouse.",
            "Adaptive ist die übliche Mausreaktion.",
            "Adaptive est la réponse de souris la plus courante.",
            "Adaptive es la respuesta de ratón más habitual.",
            "Adaptive — обычный отклик мыши.",
            "Adaptive é a resposta de mouse mais comum.",
        ),
        AccelerationFlatDetail => (
            "Flat：线性响应，适合绘图与游戏。",
            "Flat: linear response, suited to drawing and games.",
            "Flat：線形応答で、描画やゲームに向きます。",
            "Flat: risposta lineare, adatta a disegno e giochi.",
            "Flat: lineare Reaktion, geeignet für Zeichnen und Spiele.",
            "Flat : réponse linéaire, adaptée au dessin et aux jeux.",
            "Flat: respuesta lineal, adecuada para dibujo y juegos.",
            "Flat: линейный отклик, подходит для рисования и игр.",
            "Flat: resposta linear, adequada para desenho e jogos.",
        ),
        Touchpad => (
            "触控板", "Touchpad", "タッチパッド", "Touchpad", "Touchpad",
            "Pavé tactile", "Panel táctil", "Тачпад", "Touchpad",
        ),
        NaturalScroll => (
            "自然滚动", "Natural scrolling", "ナチュラルスクロール",
            "Scorrimento naturale", "Natürliches Scrollen",
            "Défilement naturel", "Desplazamiento natural",
            "Естественная прокрутка", "Rolagem natural",
        ),
        NaturalScrollDetail => (
            "手指向上，内容向上。由 libinput 的默认配置决定。",
            "Fingers up, content up. Set by libinput’s default configuration.",
            "指を上へ動かすと内容も上へ。libinput の既定設定に従います。",
            "Dita in alto, contenuto in alto. Impostato dalla configurazione predefinita di libinput.",
            "Finger nach oben, Inhalt nach oben. Von der libinput-Standardkonfiguration bestimmt.",
            "Doigts vers le haut, contenu vers le haut. Défini par la configuration par défaut de libinput.",
            "Dedos hacia arriba, contenido hacia arriba. Lo define la configuración predeterminada de libinput.",
            "Пальцы вверх — содержимое вверх. Задаётся конфигурацией libinput по умолчанию.",
            "Dedos para cima, conteúdo para cima. Definido pela configuração padrão do libinput.",
        ),
        TapToClick => (
            "轻点即点击", "Tap to click", "タップでクリック", "Tocca per cliccare",
            "Tippen zum Klicken", "Toucher pour cliquer", "Tocar para hacer clic",
            "Касание вместо клика", "Tocar para clicar",
        ),
        TapToClickDetail => (
            "不需要按下触控板。", "No need to press the touchpad.",
            "タッチパッドを押し込む必要はありません。",
            "Non serve premere il touchpad.",
            "Das Touchpad muss nicht gedrückt werden.",
            "Pas besoin d’appuyer sur le pavé.",
            "No hace falta pulsar el panel.",
            "Нажимать на тачпад не нужно.",
            "Não é preciso pressionar o touchpad.",
        ),
        ThreeFingerSwipe => (
            "三指左右滑动", "Three-finger swipe", "3 本指スワイプ",
            "Scorri con tre dita", "Drei-Finger-Wischen",
            "Balayage à trois doigts", "Deslizar con tres dedos",
            "Свайп тремя пальцами", "Deslizar com três dedos",
        ),
        ThreeFingerSwipeDetail => (
            "切换工作区；三指上滑打开概览。",
            "Switches workspaces; swipe up with three fingers for the overview.",
            "ワークスペースを切り替えます。3 本指で上へスワイプすると概要を開きます。",
            "Cambia area di lavoro; scorri su con tre dita per la panoramica.",
            "Wechselt Arbeitsflächen; mit drei Fingern nach oben öffnet die Übersicht.",
            "Change d’espace de travail ; balayez vers le haut à trois doigts pour la vue d’ensemble.",
            "Cambia de espacio de trabajo; desliza hacia arriba con tres dedos para la vista general.",
            "Переключает рабочие области; свайп вверх тремя пальцами открывает обзор.",
            "Troca de área de trabalho; deslize para cima com três dedos para abrir a visão geral.",
        ),
        Test => (
            "测试", "Test", "テスト", "Prova", "Test",
            "Test", "Prueba", "Проверка", "Teste",
        ),
        MovePointerHere => (
            "把指针移到此处", "Move the pointer here", "ポインターをここへ移動",
            "Sposta qui il puntatore", "Zeiger hierher bewegen",
            "Déplacez le pointeur ici", "Mueve el puntero aquí",
            "Переместите указатель сюда", "Mova o ponteiro até aqui",
        ),
        FeelPointerHere => (
            "感受当前速度与加速度。", "Feel the current speed and acceleration.",
            "現在の速度と加速を確かめます。",
            "Percepisci velocità e accelerazione attuali.",
            "Spüre aktuelle Geschwindigkeit und Beschleunigung.",
            "Ressentez la vitesse et l’accélération actuelles.",
            "Nota la velocidad y la aceleración actuales.",
            "Оцените текущую скорость и ускорение.",
            "Sinta a velocidade e a aceleração atuais.",
        ),

        // ---- power -------------------------------------------------------
        PowerModes => (
            "电源模式", "Power modes", "電源モード", "Modalità di alimentazione",
            "Energiemodi", "Modes d’alimentation", "Modos de energía",
            "Режимы питания", "Modos de energia",
        ),
        PowerModeNote => (
            "平衡 · 未接入 power-profiles-daemon",
            "Balanced · power-profiles-daemon not connected",
            "バランス · power-profiles-daemon 未接続",
            "Bilanciato · power-profiles-daemon non connesso",
            "Ausgeglichen · power-profiles-daemon nicht verbunden",
            "Équilibré · power-profiles-daemon non connecté",
            "Equilibrado · power-profiles-daemon no conectado",
            "Сбалансированный · power-profiles-daemon не подключён",
            "Equilibrado · power-profiles-daemon não conectado",
        ),
        Balanced => (
            "平衡", "Balanced", "バランス", "Bilanciato", "Ausgeglichen",
            "Équilibré", "Equilibrado", "Сбалансированный", "Equilibrado",
        ),
        Performance => (
            "性能", "Performance", "パフォーマンス", "Prestazioni", "Leistung",
            "Performances", "Rendimiento", "Производительность", "Desempenho",
        ),
        Saver => (
            "节能", "Power saver", "省電力", "Risparmio", "Energiesparen",
            "Économies", "Ahorro", "Экономия", "Economia",
        ),
        ScreenAndSleep => (
            "屏幕与睡眠", "Screen and sleep", "画面とスリープ", "Schermo e sospensione",
            "Bildschirm und Ruhezustand", "Écran et veille",
            "Pantalla y suspensión", "Экран и сон", "Tela e suspensão",
        ),
        BlankScreen => (
            "空白屏幕", "Blank screen", "画面を消す", "Spegni schermo",
            "Bildschirm abdunkeln", "Éteindre l’écran", "Apagar pantalla",
            "Гасить экран", "Desligar tela",
        ),
        BlankScreenDetail => (
            "无操作后关闭显示。", "Turns the display off after inactivity.",
            "無操作で画面を消します。", "Spegne il display dopo inattività.",
            "Schaltet das Display nach Leerlauf aus.",
            "Éteint l’écran après inactivité.",
            "Apaga la pantalla tras inactividad.",
            "Выключает дисплей после простоя.",
            "Desliga a tela após inatividade.",
        ),
        AutoSuspend => (
            "自动挂起", "Auto suspend", "自動サスペンド", "Sospensione automatica",
            "Automatisch schlafen", "Veille automatique", "Suspensión automática",
            "Автосон", "Suspensão automática",
        ),
        AutoSuspendDetail => (
            "使用电池时。Aurora 只睡眠，不休眠。",
            "On battery. Aurora only sleeps, never hibernates.",
            "バッテリー使用時。Aurora はスリープのみで、休止はしません。",
            "A batteria. Aurora va solo in sospensione, mai in ibernazione.",
            "Im Akkubetrieb. Aurora schläft nur, es ruht nicht.",
            "Sur batterie. Aurora se met en veille, jamais en hibernation.",
            "Con batería. Aurora solo suspende, nunca hiberna.",
            "От батареи. Aurora только засыпает, без гибернации.",
            "Na bateria. O Aurora apenas suspende, sem hibernar.",
        ),
        PreventSleep => (
            "阻止睡眠", "Prevent sleep", "スリープを防ぐ", "Impedisci sospensione",
            "Schlaf verhindern", "Empêcher la veille", "Evitar suspensión",
            "Не давать засыпать", "Impedir suspensão",
        ),
        PreventSleepOnDetail => (
            "正在持有 logind 抑制器：机器不会自行睡眠。",
            "Holding a logind inhibitor: the machine will not sleep on its own.",
            "logind の抑制子を保持中：マシンは自動でスリープしません。",
            "Inibizione logind attiva: il sistema non si sospende da solo.",
            "Ein logind-Inhibitor ist aktiv: Der Rechner schläft nicht von selbst.",
            "Inhibiteur logind actif : la machine ne se mettra pas en veille.",
            "Inhibidor de logind activo: el equipo no se suspenderá solo.",
            "Удерживается ингибитор logind: машина не заснёт сама.",
            "Inibidor do logind ativo: a máquina não suspende sozinha.",
        ),
        PreventSleepOffDetail => (
            "演示或下载时保持唤醒。",
            "Keep awake during presentations or downloads.",
            "プレゼンやダウンロード中にスリープを防ぎます。",
            "Mantieni attivo durante presentazioni o download.",
            "Während Präsentationen oder Downloads wach halten.",
            "Garder éveillé pendant une présentation ou un téléchargement.",
            "Mantener despierto durante presentaciones o descargas.",
            "Не засыпать во время презентаций или загрузок.",
            "Manter acordado durante apresentações ou downloads.",
        ),
        Never => (
            "从不", "Never", "しない", "Mai", "Nie",
            "Jamais", "Nunca", "Никогда", "Nunca",
        ),
        /// A power timer value in minutes.
        Minutes => (
            "{} 分钟", "{} min", "{} 分", "{} min", "{} Min.",
            "{} min", "{} min", "{} мин", "{} min",
        ),
        SuspendBeforeBlankNote => (
            "睡眠比空白更早：屏幕只会在机器入睡时变暗。",
            "Suspend comes before blank: the screen only dims when the machine sleeps.",
            "スリープが画面消灯より先です。画面はスリープ時だけ暗くなります。",
            "La sospensione precede lo spegnimento: lo schermo si oscura solo quando il sistema dorme.",
            "Schlafen kommt vor Abdunkeln: Der Bildschirm wird nur dunkel, wenn der Rechner schläft.",
            "La veille précède l’extinction : l’écran ne s’assombrit qu’au moment où la machine dort.",
            "La suspensión precede al apagado: la pantalla solo se oscurece cuando el equipo duerme.",
            "Сон раньше гашения: экран тускнеет только при засыпании.",
            "A suspensão vem antes do desligamento: a tela só escurece quando a máquina dorme.",
        ),
        PowerPolicyNote => (
            "电源操作通过 systemd-logind；关机/重启前会显示 30 秒倒计时与取消按钮。",
            "Power actions go through systemd-logind; shutdown and restart show a 30-second countdown with Cancel.",
            "電源操作は systemd-logind 経由です。シャットダウン/再起動前に 30 秒のカウントダウンとキャンセルボタンが表示されます。",
            "Le azioni di alimentazione passano da systemd-logind; spegnimento e riavvio mostrano un conto alla rovescia di 30 secondi con Annulla.",
            "Energieaktionen laufen über systemd-logind; Herunterfahren und Neustart zeigen einen 30-Sekunden-Countdown mit Abbrechen.",
            "Les actions d’alimentation passent par systemd-logind ; l’arrêt et le redémarrage affichent un compte à rebours de 30 secondes avec Annuler.",
            "Las acciones de energía pasan por systemd-logind; apagar y reiniciar muestran una cuenta atrás de 30 segundos con Cancelar.",
            "Питанием управляет systemd-logind; перед выключением и перезагрузкой показывается 30-секундный отсчёт с отменой.",
            "As ações de energia passam pelo systemd-logind; desligar e reiniciar mostram uma contagem de 30 segundos com Cancelar.",
        ),

        // ---- default applications ---------------------------------------
        FilesAndLinks => (
            "文件与链接", "Files and links", "ファイルとリンク", "File e collegamenti",
            "Dateien und Links", "Fichiers et liens", "Archivos y enlaces",
            "Файлы и ссылки", "Arquivos e links",
        ),
        /// Configured rows out of the total.
        DefaultsConfigured => (
            "{} / {} 项已设置", "{} of {} set", "{} / {} 件を設定済み",
            "{} di {} impostati", "{} von {} festgelegt", "{} sur {} définis",
            "{} de {} configurados", "Настроено {} из {}", "{} de {} definidos",
        ),
        NoAppDeclares => (
            "没有已安装的应用声明这个类型。",
            "No installed app declares this type.",
            "この種類を宣言するインストール済みアプリはありません。",
            "Nessuna app installata dichiara questo tipo.",
            "Keine installierte App deklariert diesen Typ.",
            "Aucune application installée ne déclare ce type.",
            "Ninguna aplicación instalada declara este tipo.",
            "Ни одно установленное приложение не объявляет этот тип.",
            "Nenhum app instalado declara este tipo.",
        ),
        DefaultsNote => (
            "更改写入 $XDG_CONFIG_HOME/mimeapps.list，对下一个打开的文件生效。",
            "Changes are written to $XDG_CONFIG_HOME/mimeapps.list and apply to the next file opened.",
            "変更は $XDG_CONFIG_HOME/mimeapps.list に書き込まれ、次に開くファイルから有効になります。",
            "Le modifiche vanno in $XDG_CONFIG_HOME/mimeapps.list e valgono dal prossimo file aperto.",
            "Änderungen gehen in $XDG_CONFIG_HOME/mimeapps.list und gelten für die nächste geöffnete Datei.",
            "Les changements sont écrits dans $XDG_CONFIG_HOME/mimeapps.list et s’appliquent au prochain fichier ouvert.",
            "Los cambios se escriben en $XDG_CONFIG_HOME/mimeapps.list y se aplican al siguiente archivo que se abra.",
            "Изменения записываются в $XDG_CONFIG_HOME/mimeapps.list и действуют для следующего открытого файла.",
            "As mudanças são gravadas em $XDG_CONFIG_HOME/mimeapps.list e valem para o próximo arquivo aberto.",
        ),
        DefaultsNotLoaded => (
            "应用列表尚未加载", "The application list is not loaded",
            "アプリ一覧が読み込まれていません", "L’elenco applicazioni non è caricato",
            "Die App-Liste ist nicht geladen",
            "La liste des applications n’est pas chargée",
            "La lista de aplicaciones no está cargada",
            "Список приложений не загружен",
            "A lista de aplicativos não foi carregada",
        ),
        NoPageRow => (
            "没有第 {} 行", "No page row {}", "{} 行目はありません",
            "Nessuna riga {}", "Keine Zeile {}", "Aucune ligne {}",
            "No existe la fila {}", "Нет строки {}", "Não há linha {}",
        ),
        /// Candidate index, MIME type, then how many candidates exist.
        NoCandidate => (
            "{} 没有候选 {}（可用 {} 个）", "No candidate {} for {} ({} available)",
            "{} に候補 {} はありません（{} 件あり）",
            "Nessun candidato {} per {} ({} disponibili)",
            "Kein Kandidat {} für {} ({} verfügbar)",
            "Aucun candidat {} pour {} ({} disponibles)",
            "No hay candidato {} para {} ({} disponibles)",
            "Нет кандидата {} для {} (доступно {})",
            "Nenhum candidato {} para {} ({} disponíveis)",
        ),
        /// Application, MIME type, then the file the choice was written to.
        DefaultSaved => (
            "{} 现在打开 {}（{}）", "{} now opens {} ({})",
            "{} が {} を開くようになりました（{}）", "{} ora apre {} ({})",
            "{} öffnet jetzt {} ({})", "{} ouvre désormais {} ({})",
            "{} ahora abre {} ({})", "{} теперь открывает {} ({})",
            "{} agora abre {} ({})",
        ),
        DefaultSaveFailed => (
            "无法保存默认应用：{}", "Could not save the default: {}",
            "既定のアプリを保存できませんでした：{}",
            "Impossibile salvare l’app predefinita: {}",
            "Standard-App konnte nicht gespeichert werden: {}",
            "Impossible d’enregistrer l’application par défaut : {}",
            "No se pudo guardar la aplicación predeterminada: {}",
            "Не удалось сохранить приложение по умолчанию: {}",
            "Não foi possível salvar o app padrão: {}",
        ),
        /// The configured rows plus a clipped-row count, when one row is open.
        DefaultsConfiguredMore => (
            "{} / {} 项已设置 · 还有 {} 项未显示",
            "{} of {} set · {} more not shown",
            "{} / {} 件を設定済み · 未表示 {} 件",
            "{} di {} impostati · altri {} non mostrati",
            "{} von {} festgelegt · {} weitere nicht angezeigt",
            "{} sur {} définis · {} autres non affichés",
            "{} de {} configurados · {} más sin mostrar",
            "Настроено {} из {} · ещё {} не показано",
            "{} de {} definidos · mais {} não exibidos",
        ),
        /// The table's first column: the 14 curated default-application types.
        TypeWeb => (
            "网页", "Web pages", "ウェブページ", "Pagine web", "Webseiten",
            "Pages web", "Páginas web", "Веб-страницы", "Páginas da web",
        ),
        TypePlainText => (
            "纯文本", "Plain text", "プレーンテキスト", "Testo semplice",
            "Reiner Text", "Texte brut", "Texto sin formato", "Простой текст",
            "Texto simples",
        ),
        TypePdf => (
            "PDF", "PDF", "PDF", "PDF", "PDF", "PDF", "PDF", "PDF", "PDF",
        ),
        TypeImage => (
            "图片", "Images", "画像", "Immagini", "Bilder",
            "Images", "Imágenes", "Изображения", "Imagens",
        ),
        TypePhotoJpeg => (
            "照片（JPEG）", "Photos (JPEG)", "写真（JPEG）", "Foto (JPEG)",
            "Fotos (JPEG)", "Photos (JPEG)", "Fotos (JPEG)",
            "Фотографии (JPEG)", "Fotos (JPEG)",
        ),
        TypeAudio => (
            "音频", "Audio", "オーディオ", "Audio", "Audio",
            "Audio", "Audio", "Аудио", "Áudio",
        ),
        TypeVideo => (
            "视频", "Video", "動画", "Video", "Video",
            "Vidéo", "Vídeo", "Видео", "Vídeo",
        ),
        TypeArchive => (
            "压缩包", "Archives", "アーカイブ", "Archivi", "Archive",
            "Archives", "Archivos comprimidos", "Архивы", "Arquivos compactados",
        ),
        TypeJson => (
            "JSON", "JSON", "JSON", "JSON", "JSON", "JSON", "JSON", "JSON", "JSON",
        ),
        TypeFont => (
            "字体", "Fonts", "フォント", "Caratteri", "Schriften",
            "Polices", "Fuentes", "Шрифты", "Fontes",
        ),
        TypeFolder => (
            "文件夹", "Folders", "フォルダー", "Cartelle", "Ordner",
            "Dossiers", "Carpetas", "Папки", "Pastas",
        ),
        TypeScript => (
            "脚本", "Scripts", "スクリプト", "Script", "Skripte",
            "Scripts", "Scripts", "Скрипты", "Scripts",
        ),
        TypeTorrent => (
            "种子文件", "Torrents", "トレント", "Torrent", "Torrents",
            "Torrents", "Torrents", "Торренты", "Torrents",
        ),
        TypeUnknownFile => (
            "未知文件", "Unknown files", "不明なファイル", "File sconosciuti",
            "Unbekannte Dateien", "Fichiers inconnus", "Archivos desconocidos",
            "Неизвестные файлы", "Arquivos desconhecidos",
        ),
        /// No installed application claims the row's MIME type.
        NoAppDefault => (
            "没有应用", "No app", "アプリなし", "Nessuna app", "Keine App",
            "Aucune application", "Ninguna aplicación", "Нет приложения",
            "Nenhum app",
        ),
        /// The first matching application, used when no default is set.
        FirstMatch => (
            "{}（第一个匹配）", "{} (first match)", "{}（最初の一致）",
            "{} (prima corrispondenza)", "{} (erste Übereinstimmung)",
            "{} (première correspondance)", "{} (primera coincidencia)",
            "{} (первое совпадение)", "{} (primeira correspondência)",
        ),

        // ---- sound -------------------------------------------------------
        Output => (
            "输出", "Output", "出力", "Uscita", "Ausgabe",
            "Sortie", "Salida", "Выход", "Saída",
        ),
        NoAudioDevice => (
            "没有检测到音频设备", "No audio device detected",
            "オーディオデバイスが見つかりません", "Nessun dispositivo audio rilevato",
            "Kein Audiogerät gefunden", "Aucun périphérique audio détecté",
            "No se detecta ningún dispositivo de audio",
            "Аудиоустройства не найдены", "Nenhum dispositivo de áudio detectado",
        ),
        NoAlsaPipewire => (
            "这个环境里没有 ALSA 与 PipeWire。",
            "This environment has no ALSA or PipeWire.",
            "この環境には ALSA も PipeWire もありません。",
            "Questo ambiente non ha ALSA né PipeWire.",
            "Diese Umgebung hat weder ALSA noch PipeWire.",
            "Cet environnement n’a ni ALSA ni PipeWire.",
            "Este entorno no tiene ALSA ni PipeWire.",
            "В этом окружении нет ALSA и PipeWire.",
            "Este ambiente não tem ALSA nem PipeWire.",
        ),
        PipewirePulseDown => (
            "PipeWire-Pulse 未运行；音量控制不可用。",
            "PipeWire-Pulse is not running; volume control is unavailable.",
            "PipeWire-Pulse が動作していないため、音量を操作できません。",
            "PipeWire-Pulse non è in esecuzione; il volume non è disponibile.",
            "PipeWire-Pulse läuft nicht; die Lautstärke ist nicht verfügbar.",
            "PipeWire-Pulse n’est pas actif ; le volume est indisponible.",
            "PipeWire-Pulse no está en ejecución; el volumen no está disponible.",
            "PipeWire-Pulse не запущен; громкость недоступна.",
            "O PipeWire-Pulse não está em execução; o volume não está disponível.",
        ),
        NoMixer => (
            "没有可用的混音器", "No mixer available", "利用できるミキサーがありません",
            "Nessun mixer disponibile", "Kein Mixer verfügbar",
            "Aucun mixeur disponible", "No hay mezclador disponible",
            "Микшер недоступен", "Nenhum mixer disponível",
        ),
        NoMixerDetail => (
            "启动 PipeWire-Pulse 后这里会显示当前输出音量。",
            "Start PipeWire-Pulse and the current output volume appears here.",
            "PipeWire-Pulse を起動すると、ここに現在の出力音量が表示されます。",
            "Avvia PipeWire-Pulse e qui compare il volume di uscita attuale.",
            "Starte PipeWire-Pulse, dann erscheint hier die aktuelle Ausgangslautstärke.",
            "Lancez PipeWire-Pulse et le volume de sortie actuel apparaîtra ici.",
            "Inicia PipeWire-Pulse y aquí aparecerá el volumen de salida actual.",
            "Запустите PipeWire-Pulse, и здесь появится текущая громкость выхода.",
            "Inicie o PipeWire-Pulse e o volume de saída atual aparecerá aqui.",
        ),
        OtherDevices => (
            "其他设备", "Other devices", "その他のデバイス", "Altri dispositivi",
            "Weitere Geräte", "Autres appareils", "Otros dispositivos",
            "Другие устройства", "Outros dispositivos",
        ),
        /// ALSA card index, then the card's name.
        AlsaCard => (
            "声卡 {} · {}", "Card {} · {}", "サウンドカード {} · {}",
            "Scheda audio {} · {}", "Karte {} · {}", "Carte {} · {}",
            "Tarjeta {} · {}", "Карта {} · {}", "Placa {} · {}",
        ),
        AlsaCardDetail => (
            "ALSA 声卡；PipeWire 会把它接成一个节点。",
            "An ALSA sound card; PipeWire exposes it as a node.",
            "ALSA サウンドカード。PipeWire がノードとして公開します。",
            "Scheda audio ALSA; PipeWire la espone come nodo.",
            "Eine ALSA-Soundkarte; PipeWire stellt sie als Knoten bereit.",
            "Carte son ALSA ; PipeWire l’expose comme un nœud.",
            "Tarjeta de sonido ALSA; PipeWire la expone como un nodo.",
            "Звуковая карта ALSA; PipeWire подключает её как узел.",
            "Placa de som ALSA; o PipeWire a expõe como nó.",
        ),
        Input => (
            "输入", "Input", "入力", "Ingresso", "Eingabe",
            "Entrée", "Entrada", "Вход", "Entrada",
        ),
        BuiltInMicrophone => (
            "内置麦克风", "Built-in microphone", "内蔵マイク", "Microfono integrato",
            "Eingebautes Mikrofon", "Microphone intégré", "Micrófono integrado",
            "Встроенный микрофон", "Microfone integrado",
        ),
        MicrophoneDetail => (
            "降噪 · 默认输入", "Noise reduction · default input",
            "ノイズ低減 · 既定の入力", "Riduzione rumore · ingresso predefinito",
            "Rauschunterdrückung · Standardeingabe",
            "Réduction du bruit · entrée par défaut",
            "Reducción de ruido · entrada predeterminada",
            "Шумоподавление · вход по умолчанию",
            "Redução de ruído · entrada padrão",
        ),
        NoOtherAudio => (
            "没有其他音频设备", "No other audio devices",
            "他のオーディオデバイスはありません", "Nessun altro dispositivo audio",
            "Keine weiteren Audiogeräte", "Aucun autre périphérique audio",
            "No hay otros dispositivos de audio", "Других аудиоустройств нет",
            "Nenhum outro dispositivo de áudio",
        ),
        NoOtherAudioDetail => (
            "连接耳机、USB 声卡或显示器音频后会出现在这里。",
            "Headphones, USB sound cards and monitor audio appear here once connected.",
            "ヘッドホン、USB サウンドカード、モニターの音声は接続後にここへ表示されます。",
            "Cuffie, schede audio USB e audio del monitor compaiono qui una volta collegati.",
            "Kopfhörer, USB-Soundkarten und Monitor-Audio erscheinen hier, sobald sie verbunden sind.",
            "Casques, cartes son USB et audio de l’écran apparaissent ici une fois connectés.",
            "Los auriculares, las tarjetas de sonido USB y el audio del monitor aparecen aquí al conectarlos.",
            "Наушники, USB-звуковые карты и звук монитора появятся здесь после подключения.",
            "Fones, placas de som USB e áudio do monitor aparecem aqui quando conectados.",
        ),
        AudioPolicyNote => (
            "会话使用 PipeWire；按应用的录音与播放遵循应用策略。",
            "The session uses PipeWire; per-app recording and playback follow app policy.",
            "セッションは PipeWire を使用し、アプリごとの録音・再生はアプリのポリシーに従います。",
            "La sessione usa PipeWire; registrazione e riproduzione per app seguono i criteri dell’app.",
            "Die Sitzung nutzt PipeWire; Aufnahme und Wiedergabe je App folgen der App-Richtlinie.",
            "La session utilise PipeWire ; l’enregistrement et la lecture par application suivent la stratégie de l’application.",
            "La sesión usa PipeWire; la grabación y reproducción por aplicación siguen la política de la app.",
            "Сеанс использует PipeWire; запись и воспроизведение в приложениях подчиняются их политике.",
            "A sessão usa PipeWire; gravação e reprodução por app seguem a política do app.",
        ),
        /// An audio sink's detail at this volume.
        SystemOutputVolume => (
            "系统输出 · {}%", "System output · {}%", "システム出力 · {}%",
            "Uscita di sistema · {}%", "Systemausgabe · {}%",
            "Sortie système · {}%", "Salida del sistema · {}%",
            "Системный выход · {}%", "Saída do sistema · {}%",
        ),
        /// A muted audio sink's detail at this volume.
        MutedVolume => (
            "已静音 · {}%", "Muted · {}%", "ミュート · {}%", "Muto · {}%",
            "Stumm · {}%", "Muet · {}%", "Silenciado · {}%",
            "Без звука · {}%", "Mudo · {}%",
        ),

        // ---- permissions -------------------------------------------------
        /// App-space count, then how many of them allow network.
        SandboxSummary => (
            "{} 个应用空间 · {} 个允许联网 · 默认拒绝网络",
            "{} app spaces · {} with network · network denied by default",
            "{} 個のアプリ空間 · {} 件がネットワーク許可 · 既定では拒否",
            "{} spazi app · {} con rete · rete negata per impostazione predefinita",
            "{} App-Bereiche · {} mit Netzwerk · Netzwerk standardmäßig verweigert",
            "{} espaces d’application · {} avec réseau · réseau refusé par défaut",
            "{} espacios de aplicación · {} con red · red denegada por defecto",
            "{} пространств приложений · {} с сетью · сеть запрещена по умолчанию",
            "{} espaços de app · {} com rede · rede negada por padrão",
        ),
        SystemReadOnly => (
            "系统空间只读", "System space is read-only",
            "システム空間は読み取り専用", "Lo spazio di sistema è in sola lettura",
            "Der Systembereich ist schreibgeschützt",
            "L’espace système est en lecture seule",
            "El espacio del sistema es de solo lectura",
            "Системное пространство только для чтения",
            "O espaço do sistema é somente leitura",
        ),
        SystemReadOnlyDetail => (
            "/usr、/etc 由签名镜像提供。",
            "/usr and /etc come from the signed image.",
            "/usr と /etc は署名済みイメージから提供されます。",
            "/usr e /etc provengono dall’immagine firmata.",
            "/usr und /etc stammen aus dem signierten Image.",
            "/usr et /etc proviennent de l’image signée.",
            "/usr y /etc provienen de la imagen firmada.",
            "/usr и /etc поставляются подписанным образом.",
            "/usr e /etc vêm da imagem assinada.",
        ),
        AppWriteScope => (
            "应用写入范围", "App write scope", "アプリの書き込み範囲",
            "Ambito di scrittura delle app", "Schreibbereich der Apps",
            "Portée d’écriture des applications", "Ámbito de escritura de las apps",
            "Область записи приложений", "Escopo de escrita dos apps",
        ),
        AppWriteScopeDetail => (
            "仅允许写入自己的 App Space 与用户选择的文件。",
            "Writes are limited to the app’s own App Space and files the user chose.",
            "書き込みは自身の App Space とユーザーが選んだファイルだけです。",
            "Le scritture sono limitate al proprio App Space e ai file scelti dall’utente.",
            "Schreibzugriff nur auf den eigenen App Space und vom Nutzer gewählte Dateien.",
            "Les écritures se limitent à son propre App Space et aux fichiers choisis par l’utilisateur.",
            "La escritura se limita a su propio App Space y a los archivos elegidos por el usuario.",
            "Запись только в собственное App Space и выбранные пользователем файлы.",
            "A escrita fica limitada ao próprio App Space e aos arquivos escolhidos pelo usuário.",
        ),
        AuditLog => (
            "审计日志", "Audit log", "監査ログ", "Registro di controllo",
            "Audit-Protokoll", "Journal d’audit", "Registro de auditoría",
            "Журнал аудита", "Registro de auditoria",
        ),
        AuditLogDetail => (
            "所有特权与 AI 操作写入哈希链。",
            "Every privileged and AI action is appended to a hash chain.",
            "特権操作と AI 操作はすべてハッシュチェーンに記録されます。",
            "Ogni azione privilegiata e AI va in una catena di hash.",
            "Jede privilegierte und KI-Aktion wird an eine Hash-Kette angehängt.",
            "Chaque action privilégiée et IA est ajoutée à une chaîne de hachage.",
            "Toda acción privilegiada y de IA se añade a una cadena de hash.",
            "Каждое привилегированное действие и действие ИИ добавляется в хеш-цепочку.",
            "Toda ação privilegiada e de IA é anexada a uma cadeia de hash.",
        ),
        Apps => (
            "应用", "Apps", "アプリ", "App", "Apps",
            "Applications", "Aplicaciones", "Приложения", "Apps",
        ),
        NoAppSpaces => (
            "还没有应用空间", "No app spaces yet", "アプリ空間はまだありません",
            "Nessuno spazio app", "Noch keine App-Bereiche",
            "Aucun espace d’application", "Aún no hay espacios de aplicación",
            "Пространств приложений пока нет", "Nenhum espaço de app ainda",
        ),
        NoAppSpacesDetail => (
            "每次沙箱启动都会创建一个；启动任意应用后这里会出现。",
            "One is created each time a sandbox starts; launch any app and it appears here.",
            "サンドボックス起動ごとに作成され、アプリを起動するとここに表示されます。",
            "Ne viene creato uno a ogni avvio della sandbox; avvia un’app e comparirà qui.",
            "Bei jedem Sandbox-Start wird einer angelegt; starte eine App und er erscheint hier.",
            "Un espace est créé à chaque démarrage de bac à sable ; lancez une application et il apparaîtra ici.",
            "Se crea uno cada vez que arranca el sandbox; inicia una app y aparecerá aquí.",
            "Он создаётся при каждом запуске песочницы; запустите приложение, и он появится здесь.",
            "Um é criado a cada início do sandbox; inicie um app e ele aparecerá aqui.",
        ),
        RecentLaunches => (
            "最近启动", "Recent launches", "最近の起動", "Avvii recenti",
            "Letzte Starts", "Lancements récents", "Inicios recientes",
            "Недавние запуски", "Inicializações recentes",
        ),
        ArgsNotRecorded => (
            "参数不记录", "Arguments are not recorded", "引数は記録しません",
            "Argomenti non registrati", "Argumente werden nicht erfasst",
            "Arguments non enregistrés", "Argumentos no registrados",
            "Аргументы не записываются", "Argumentos não registrados",
        ),
        NoAuditRecords => (
            "还没有审计记录", "No audit records yet", "監査記録はまだありません",
            "Nessun record di controllo", "Noch keine Audit-Einträge",
            "Aucun enregistrement d’audit", "Aún no hay registros de auditoría",
            "Записей аудита пока нет", "Nenhum registro de auditoria ainda",
        ),
        NoAuditRecordsDetail => (
            "启动应用后，这里会按时间列出应用 ID 与程序路径。",
            "After an app launches, its ID and program path are listed here by time.",
            "アプリを起動すると、アプリ ID とプログラムのパスが時刻順に表示されます。",
            "Dopo l’avvio di un’app, qui compaiono ID e percorso del programma in ordine di tempo.",
            "Nach dem Start einer App werden hier App-ID und Programmpfad nach Zeit aufgeführt.",
            "Après le lancement d’une application, son ID et le chemin du programme sont listés ici par ordre chronologique.",
            "Tras iniciar una aplicación, aquí se listan su ID y la ruta del programa por hora.",
            "После запуска приложения здесь по времени перечисляются ID и путь программы.",
            "Após iniciar um app, o ID e o caminho do programa são listados aqui por horário.",
        ),
        PermissionsNote => (
            "AI 读取剪贴板、读取其他应用文件都需要单独许可，不能复用这里的权限。",
            "AI reading the clipboard or another app’s files needs separate consent and cannot reuse these permissions.",
            "AI がクリップボードや他のアプリのファイルを読むには個別の許可が必要で、ここの権限は再利用できません。",
            "L’AI che legge gli appunti o i file di altre app richiede un consenso separato e non può riusare questi permessi.",
            "Liest die KI die Zwischenablage oder Dateien anderer Apps, braucht sie eine eigene Zustimmung; diese Berechtigungen gelten dafür nicht.",
            "L’IA qui lit le presse-papiers ou les fichiers d’une autre application doit obtenir un accord distinct et ne peut pas réutiliser ces autorisations.",
            "Que la IA lea el portapapeles o archivos de otra app requiere un consentimiento aparte y no puede reutilizar estos permisos.",
            "Чтение ИИ буфера обмена или файлов другого приложения требует отдельного согласия; эти разрешения не переиспользуются.",
            "A IA ler a área de transferência ou arquivos de outro app exige consentimento separado e não pode reutilizar estas permissões.",
        ),
        /// An app space's policy line with its memory cap.
        NetworkPolicyOn => (
            "联网 · {} MiB", "network · {} MiB", "ネットワーク · {} MiB",
            "rete · {} MiB", "Netzwerk · {} MiB", "réseau · {} MiB",
            "red · {} MiB", "сеть · {} MiB", "rede · {} MiB",
        ),
        /// An app space's policy line when network is denied.
        NetworkPolicyOff => (
            "无网络 · {} MiB", "no network · {} MiB",
            "ネットワークなし · {} MiB", "senza rete · {} MiB",
            "kein Netzwerk · {} MiB", "sans réseau · {} MiB",
            "sin red · {} MiB", "без сети · {} MiB", "sem rede · {} MiB",
        ),

        // ---- updates -----------------------------------------------------
        UpdateAvailable => (
            "可以更新", "Update available", "更新できます",
            "Aggiornamento disponibile", "Update verfügbar",
            "Mise à jour disponible", "Actualización disponible",
            "Доступно обновление", "Atualização disponível",
        ),
        Checking => (
            "正在检查", "Checking", "確認中", "Verifica in corso",
            "Wird geprüft", "Vérification", "Comprobando", "Проверка", "Verificando",
        ),
        DownloadingProgress => (
            "正在下载 {}%", "Downloading {}%", "ダウンロード中 {}%",
            "Download {}%", "Lade {} %", "Téléchargement {} %",
            "Descargando {} %", "Загрузка {} %", "Baixando {} %",
        ),
        ApplyingApps => (
            "正在更新应用", "Updating apps", "アプリを更新中",
            "Aggiornamento app", "Apps werden aktualisiert",
            "Mise à jour des applications", "Actualizando aplicaciones",
            "Обновление приложений", "Atualizando apps",
        ),
        Ready => (
            "已就绪", "Ready", "準備完了", "Pronto", "Bereit",
            "Prêt", "Listo", "Готово", "Pronto",
        ),
        RebootToImage => (
            "重启后进入新镜像。", "Reboot to enter the new image.",
            "再起動すると新しいイメージで起動します。",
            "Riavvia per passare alla nuova immagine.",
            "Nach dem Neustart wird das neue Image gestartet.",
            "Redémarrez pour passer à la nouvelle image.",
            "Reinicia para entrar en la nueva imagen.",
            "Перезагрузитесь, чтобы перейти к новому образу.",
            "Reinicie para entrar na nova imagem.",
        ),
        Rebooting => (
            "正在重启", "Rebooting", "再起動中", "Riavvio",
            "Neustart läuft", "Redémarrage", "Reiniciando", "Перезагрузка",
            "Reiniciando",
        ),
        UpdateFailed => (
            "更新失败", "Update failed", "更新に失敗しました",
            "Aggiornamento non riuscito", "Update fehlgeschlagen",
            "Échec de la mise à jour", "Error de actualización",
            "Ошибка обновления", "Falha na atualização",
        ),
        UpdateServiceUnreachable => (
            "无法连接更新服务。", "Update service not reachable.",
            "更新サービスに接続できません。",
            "Servizio di aggiornamento non raggiungibile.",
            "Update-Dienst nicht erreichbar.",
            "Service de mise à jour injoignable.",
            "No se puede contactar con el servicio de actualización.",
            "Служба обновлений недоступна.",
            "Serviço de atualização inacessível.",
        ),
        AppsUpdatable => (
            "{} 个应用可更新", "{} apps can update", "{} 個のアプリを更新できます",
            "{} app aggiornabili", "{} Apps aktualisierbar",
            "{} applications à mettre à jour", "{} aplicaciones actualizables",
            "Доступно обновлений приложений: {}", "{} apps podem ser atualizados",
        ),
        ImageUpToDate => (
            "系统镜像已是最新。", "The system image is up to date.",
            "システムイメージは最新です。", "L’immagine di sistema è aggiornata.",
            "Das System-Image ist aktuell.", "L’image système est à jour.",
            "La imagen del sistema está actualizada.",
            "Системный образ обновлён.", "A imagem do sistema está atualizada.",
        ),
        SystemUpToDate => (
            "系统已是最新", "The system is up to date", "システムは最新です",
            "Il sistema è aggiornato", "Das System ist aktuell",
            "Le système est à jour", "El sistema está actualizado",
            "Система обновлена", "O sistema está atualizado",
        ),
        CurrentImageIs => (
            "当前镜像：{}", "Current image: {}", "現在のイメージ：{}",
            "Immagine attuale: {}", "Aktuelles Image: {}",
            "Image actuelle : {}", "Imagen actual: {}",
            "Текущий образ: {}", "Imagem atual: {}",
        ),
        UnknownImage => (
            "未知镜像", "Unknown image", "不明なイメージ", "Immagine sconosciuta",
            "Unbekanntes Image", "Image inconnue", "Imagen desconocida",
            "Неизвестный образ", "Imagem desconhecida",
        ),
        AppsCheckFailed => (
            "部分应用更新未能检查，请重试。", "Some app updates could not be checked. Try again.",
            "一部のアプリの更新を確認できませんでした。再試行してください。",
            "Impossibile verificare alcuni aggiornamenti delle app. Riprova.",
            "Einige App-Updates konnten nicht geprüft werden. Erneut versuchen.",
            "Certaines mises à jour d’applications n’ont pas pu être vérifiées. Réessayez.",
            "No se pudieron buscar algunas actualizaciones de aplicaciones. Inténtalo de nuevo.",
            "Не удалось проверить обновления некоторых приложений. Повторите попытку.",
            "Não foi possível verificar algumas atualizações de aplicativos. Tente novamente.",
        ),
        CurrentSystem => (
            "当前系统", "Current system", "現在のシステム", "Sistema attuale",
            "Aktuelles System", "Système actuel", "Sistema actual",
            "Текущая система", "Sistema atual",
        ),
        /// The current image's row title. `immutable` is a product term.
        ImmutableCurrent => (
            "{} · immutable", "{} · immutable", "{} · immutable", "{} · immutable",
            "{} · immutable", "{} · immutable", "{} · immutable",
            "{} · immutable", "{} · immutable",
        ),
        SignedBeforeStage => (
            "已签名 · 验证通过前不会暂存。",
            "Signed · not staged until verification passes.",
            "署名済み · 検証に合格するまでステージしません。",
            "Firmato · non preparato finché la verifica non riesce.",
            "Signiert · wird erst nach erfolgreicher Prüfung bereitgestellt.",
            "Signé · n’est préparé qu’après vérification.",
            "Firmado · no se prepara hasta que la verificación se supera.",
            "Подписан · не разворачивается до успешной проверки.",
            "Assinado · só é preparado após a verificação.",
        ),
        AvailableUpdate => (
            "可用更新", "Available update", "利用可能な更新",
            "Aggiornamento disponibile", "Verfügbares Update",
            "Mise à jour disponible", "Actualización disponible",
            "Доступное обновление", "Atualização disponível",
        ),
        RebootTonight => (
            "建议今晚重启", "Restart tonight recommended",
            "今夜の再起動をおすすめします", "Riavvio consigliato stasera",
            "Neustart heute Abend empfohlen", "Redémarrage conseillé ce soir",
            "Se recomienda reiniciar esta noche",
            "Рекомендуется перезагрузить сегодня вечером",
            "Reinício recomendado para hoje à noite",
        ),
        UpdateChannel => (
            "更新通道", "Update channel", "更新チャンネル",
            "Canale di aggiornamento", "Update-Kanal", "Canal de mise à jour",
            "Canal de actualización", "Канал обновлений", "Canal de atualização",
        ),
        ReleaseChannel => (
            "发布通道", "Release channel", "リリースチャンネル",
            "Canale di rilascio", "Release-Kanal", "Canal de publication",
            "Canal de publicación", "Канал выпуска", "Canal de lançamento",
        ),
        StableChannelDetail => (
            "稳定通道只接收经过验证的镜像。",
            "The stable channel only receives verified images.",
            "安定チャンネルは検証済みイメージのみを受け取ります。",
            "Il canale stabile riceve solo immagini verificate.",
            "Der stabile Kanal erhält nur geprüfte Images.",
            "Le canal stable ne reçoit que des images vérifiées.",
            "El canal estable solo recibe imágenes verificadas.",
            "Стабильный канал получает только проверенные образы.",
            "O canal estável recebe apenas imagens verificadas.",
        ),
        Stable => (
            "稳定", "Stable", "安定", "Stabile", "Stabil",
            "Stable", "Estable", "Стабильный", "Estável",
        ),
        Testing => (
            "测试", "Testing", "テスト", "Test", "Test",
            "Test", "Pruebas", "Тестовый", "Teste",
        ),
        RollbackDetail => (
            "回到上一个已部署的镜像。",
            "Return to the previous deployed image.",
            "前回展開したイメージに戻します。",
            "Torna all’immagine distribuita precedente.",
            "Zum zuletzt bereitgestellten Image zurückkehren.",
            "Revenir à l’image précédemment déployée.",
            "Volver a la imagen desplegada anterior.",
            "Вернуться к предыдущему развёрнутому образу.",
            "Voltar à imagem implantada anterior.",
        ),
        UpdatePolicyNote => (
            "更新通过 org.aurora.Update1 执行，需要管理员授权；上一个镜像保持可启动。",
            "Updates run through org.aurora.Update1 and need administrator authorisation; the previous image stays bootable.",
            "更新は org.aurora.Update1 経由で実行され、管理者の承認が必要です。前のイメージは起動可能なまま残ります。",
            "Gli aggiornamenti passano da org.aurora.Update1 e richiedono autorizzazione amministrativa; l’immagine precedente resta avviabile.",
            "Updates laufen über org.aurora.Update1 und brauchen eine Administratorfreigabe; das vorherige Image bleibt startbar.",
            "Les mises à jour passent par org.aurora.Update1 et nécessitent une autorisation administrateur ; l’image précédente reste amorçable.",
            "Las actualizaciones se ejecutan mediante org.aurora.Update1 y requieren autorización de administrador; la imagen anterior sigue siendo arrancable.",
            "Обновления выполняются через org.aurora.Update1 и требуют разрешения администратора; предыдущий образ остаётся загрузочным.",
            "As atualizações passam pelo org.aurora.Update1 e exigem autorização de administrador; a imagem anterior continua inicializável.",
        ),
        /// The update service's error.
        /// A staged image's version.
        StagedImage => (
            "已暂存镜像：{}", "Staged image: {}", "ステージ済みイメージ：{}",
            "Immagine preparata: {}", "Bereitgestelltes Image: {}",
            "Image préparée : {}", "Imagen preparada: {}",
            "Подготовленный образ: {}", "Imagem preparada: {}",
        ),

        // ---- about -------------------------------------------------------
        System => (
            "系统", "System", "システム", "Sistema", "System",
            "Système", "Sistema", "Система", "Sistema",
        ),
        Session => (
            "会话", "Session", "セッション", "Sessione", "Sitzung",
            "Session", "Sesión", "Сеанс", "Sessão",
        ),
        Sandbox => (
            "沙箱", "Sandbox", "サンドボックス", "Sandbox", "Sandbox",
            "Bac à sable", "Sandbox", "Песочница", "Sandbox",
        ),
        Fonts => (
            "字体", "Fonts", "フォント", "Caratteri", "Schriften",
            "Polices", "Fuentes", "Шрифты", "Fontes",
        ),
        Updates => (
            "更新", "Updates", "更新", "Aggiornamenti", "Updates",
            "Mises à jour", "Actualizaciones", "Обновления", "Atualizações",
        ),
        AppSpacesCount => (
            "{} 个应用空间", "{} app spaces", "{} 個のアプリ空間",
            "{} spazi app", "{} App-Bereiche", "{} espaces d’application",
            "{} espacios de aplicación", "{} пространств приложений",
            "{} espaços de app",
        ),
        LicensesAndCredits => (
            "许可与致谢", "Licences and credits", "ライセンスと謝辞",
            "Licenze e ringraziamenti", "Lizenzen und Danksagung",
            "Licences et remerciements", "Licencias y créditos",
            "Лицензии и благодарности", "Licenças e créditos",
        ),
        OpenSource => (
            "开源组件", "Open-source components", "オープンソースコンポーネント",
            "Componenti open source", "Open-Source-Komponenten",
            "Composants open source", "Componentes de código abierto",
            "Компоненты с открытым кодом", "Componentes de código aberto",
        ),
        OpenSourceDetail => (
            "Smithay、Inter、Noto Sans SC、JetBrains Mono 等。",
            "Smithay, Inter, Noto Sans SC, JetBrains Mono and more.",
            "Smithay、Inter、Noto Sans SC、JetBrains Mono など。",
            "Smithay, Inter, Noto Sans SC, JetBrains Mono e altri.",
            "Smithay, Inter, Noto Sans SC, JetBrains Mono und weitere.",
            "Smithay, Inter, Noto Sans SC, JetBrains Mono, etc.",
            "Smithay, Inter, Noto Sans SC, JetBrains Mono y más.",
            "Smithay, Inter, Noto Sans SC, JetBrains Mono и другие.",
            "Smithay, Inter, Noto Sans SC, JetBrains Mono e outros.",
        ),
        Privacy => (
            "隐私", "Privacy", "プライバシー", "Privacy", "Datenschutz",
            "Confidentialité", "Privacidad", "Конфиденциальность", "Privacidade",
        ),
        PrivacyDetail => (
            "本地优先；AI 云端调用需单独同意。",
            "Local first; cloud AI calls need separate consent.",
            "ローカル優先。AI のクラウド呼び出しには個別の同意が必要です。",
            "Prima il locale; le chiamate AI al cloud richiedono consenso separato.",
            "Lokal zuerst; Cloud-KI-Aufrufe brauchen eine eigene Zustimmung.",
            "Local d’abord ; les appels d’IA au cloud nécessitent un accord distinct.",
            "Primero local; las llamadas de IA a la nube requieren consentimiento aparte.",
            "Сначала локально; облачные вызовы ИИ требуют отдельного согласия.",
            "Local primeiro; chamadas de IA à nuvem exigem consentimento separado.",
        ),
        Kernel => (
            "内核", "Kernel", "カーネル", "Kernel", "Kernel",
            "Noyau", "Núcleo", "Ядро", "Kernel",
        ),
        /// A processor model with its logical-thread count.
        ProcessorThreads => (
            "{} · {} 线程", "{} · {} threads", "{} · {} スレッド",
            "{} · {} thread", "{} · {} Threads", "{} · {} threads",
            "{} · {} hilos", "{} · {} потоков", "{} · {} threads",
        ),
        Processor => (
            "处理器", "Processor", "プロセッサー", "Processore", "Prozessor",
            "Processeur", "Procesador", "Процессор", "Processador",
        ),
        Memory => (
            "内存", "Memory", "メモリ", "Memoria", "Arbeitsspeicher",
            "Mémoire", "Memoria", "Память", "Memória",
        ),
        Graphics => (
            "图形", "Graphics", "グラフィックス", "Grafica", "Grafik",
            "Graphiques", "Gráficos", "Графика", "Gráficos",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use std::collections::HashSet;

    #[test]
    fn every_settings_key_has_nine_non_empty_strings() {
        assert!(!ALL.is_empty());
        let mut seen = HashSet::new();
        for key in ALL {
            assert!(seen.insert(*key), "{key:?} is listed twice");
            for (index, text) in row(*key).iter().enumerate() {
                assert!(!text.trim().is_empty(), "{key:?} is empty at {index}");
            }
        }
    }

    #[test]
    fn every_settings_key_resolves_in_every_language() {
        for key in ALL {
            for language in Language::ALL {
                assert!(
                    !text(language, *key).trim().is_empty(),
                    "{key:?} is empty in {language:?}"
                );
            }
        }
    }

    #[test]
    fn every_settings_key_has_the_same_placeholder_count_in_nine_languages() {
        // A translation that drops or adds a `{}` would leave a literal
        // placeholder in the UI or swallow a value; the macro cannot see that,
        // so the catalogue test does.
        for key in ALL {
            let counts: Vec<usize> = row(*key)
                .iter()
                .map(|text| text.matches("{}").count())
                .collect();
            assert!(
                counts.iter().all(|count| *count == counts[0]),
                "{key:?} uses different placeholder counts: {counts:?}"
            );
            assert!(
                counts[0] <= 3,
                "{key:?} needs {} values but the macro fills at most three",
                counts[0]
            );
        }
    }

    #[test]
    fn placeholders_fill_left_to_right() {
        // Explicit languages so this test never depends on the process state
        // another test thread may be changing.
        let zh = |key, values: &[&str]| {
            let mut line = text(Language::ZhCn, key).to_string();
            for value in values {
                line = line.replacen("{}", value, 1);
            }
            line
        };
        assert_eq!(
            zh(Key::ScanResult, &["5", "120"]),
            "已扫描到 5 个网络 · 用时 120 ms"
        );
        assert_eq!(
            zh(Key::NetworkCount, &["12", "8"]),
            "共 12 个 · 显示前 8 个"
        );
        assert_eq!(
            zh(Key::NoCandidate, &["2", "text/plain", "0"]),
            "2 没有候选 text/plain（可用 0 个）"
        );
    }
}
