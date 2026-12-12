//! PolicyKit agent strings, in Language::ALL order.

use super::catalogue;

catalogue! {
    pub enum Key {
        Title => (
            "需要身份验证", "Authentication required", "認証が必要です",
            "Autenticazione richiesta", "Authentifizierung erforderlich", "Authentification requise",
            "Se requiere autenticación", "Требуется аутентификация", "Autenticação necessária",
        ),
        UpdateTitle => (
            "授权系统更新", "Authorize system updates", "システム更新を許可",
            "Autorizza gli aggiornamenti di sistema", "Systemupdates autorisieren", "Autoriser les mises à jour système",
            "Autorizar las actualizaciones del sistema", "Разрешить обновление системы", "Autorizar atualizações do sistema",
        ),
        UpdateMessage => (
            "输入管理员密码，以继续系统更新。", "Enter an administrator password to continue with the system update.",
            "システム更新を続けるには、管理者のパスワードを入力してください。",
            "Inserisci la password di un amministratore per continuare l’aggiornamento di sistema.",
            "Gib ein Administratorkennwort ein, um das Systemupdate fortzusetzen.",
            "Saisissez un mot de passe administrateur pour poursuivre la mise à jour du système.",
            "Introduce una contraseña de administrador para continuar con la actualización del sistema.",
            "Введите пароль администратора, чтобы продолжить обновление системы.",
            "Digite uma senha de administrador para continuar a atualização do sistema.",
        ),
        Account => (
            "账号：{}", "Account: {}", "アカウント：{}", "Account: {}", "Konto: {}",
            "Compte : {}", "Cuenta: {}", "Учётная запись: {}", "Conta: {}",
        ),
        Password => (
            "输入密码", "Enter password", "パスワードを入力", "Inserisci la password",
            "Kennwort eingeben", "Saisir le mot de passe", "Introduce la contraseña",
            "Введите пароль", "Digite a senha",
        ),
        Cancel => (
            "取消", "Cancel", "キャンセル", "Annulla", "Abbrechen",
            "Annuler", "Cancelar", "Отмена", "Cancelar",
        ),
        Authenticate => (
            "验证", "Authenticate", "認証する", "Autentica", "Authentifizieren",
            "Authentifier", "Autenticar", "Подтвердить", "Autenticar",
        ),
        Checking => (
            "正在验证…", "Authenticating…", "認証中…", "Autenticazione in corso…",
            "Authentifizierung läuft…", "Authentification en cours…", "Autenticando…",
            "Проверка…", "Autenticando…",
        ),
        Retry => (
            "验证失败，请重试。", "Authentication failed. Try again.", "認証に失敗しました。もう一度お試しください。",
            "Autenticazione non riuscita. Riprova.", "Authentifizierung fehlgeschlagen. Erneut versuchen.",
            "Échec de l’authentification. Réessayez.", "Error de autenticación. Inténtalo de nuevo.",
            "Не удалось выполнить аутентификацию. Повторите попытку.", "Falha na autenticação. Tente novamente.",
        ),
        Failed => (
            "身份验证失败，请关闭此窗口。", "Authentication failed. Close this window.",
            "認証に失敗しました。このウィンドウを閉じてください。",
            "Autenticazione non riuscita. Chiudi questa finestra.",
            "Authentifizierung fehlgeschlagen. Schließe dieses Fenster.",
            "Échec de l’authentification. Fermez cette fenêtre.",
            "Error de autenticación. Cierra esta ventana.",
            "Не удалось выполнить аутентификацию. Закройте это окно.",
            "Falha na autenticação. Feche esta janela.",
        ),
        Unavailable => (
            "无法启动身份验证服务。", "Could not start the authentication helper.", "認証サービスを起動できませんでした。",
            "Impossibile avviare il servizio di autenticazione.", "Der Authentifizierungsdienst konnte nicht gestartet werden.",
            "Impossible de démarrer le service d’authentification.", "No se pudo iniciar el servicio de autenticación.",
            "Не удалось запустить службу аутентификации.", "Não foi possível iniciar o serviço de autenticação.",
        ),
    }
}
