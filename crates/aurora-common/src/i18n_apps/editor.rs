//! Text Editor app strings.
//!
//! Owned by the Editor migration: edit only this file, not [`crate::i18n`] and
//! not another app's module. Row order is the one in [`crate::i18n::Language`]:
//! zh-Hans, en, ja, it, de, fr, es, ru, pt-BR.
//!
//! Chrome only: the rail, tabs, prompts, status and error lines. The document
//! itself (file names, code, gutter numbers) is user data and never goes
//! through this catalogue. Strings with values use `{}` placeholders and are
//! filled with the generated `one`/`two`/`three` helpers, so the pseudo-locale
//! transform never accents an inserted path or count.

use super::catalogue;

catalogue! {
    /// A Text Editor string, resolved through the shared pseudo-locale flag.
    pub enum Key {
        /// The window title before a document name is known.
        AppTitle => (
            "Aurora 编辑器",
            "Aurora Editor",
            "Aurora エディター",
            "Aurora Editor",
            "Aurora Editor",
            "Aurora Éditeur",
            "Aurora Editor",
            "Aurora Редактор",
            "Aurora Editor",
        ),
        /// The window title: `{}` is the document name.
        WindowTitle => (
            "{} — 编辑器",
            "{} — Editor",
            "{} — エディター",
            "{} — Editor",
            "{} — Editor",
            "{} — Éditeur",
            "{} — Editor",
            "{} — Редактор",
            "{} — Editor",
        ),
        /// The window title with the modified marker: `{}` is the document name.
        WindowTitleModified => (
            "• {} — 编辑器",
            "• {} — Editor",
            "• {} — エディター",
            "• {} — Editor",
            "• {} — Editor",
            "• {} — Éditeur",
            "• {} — Editor",
            "• {} — Редактор",
            "• {} — Editor",
        ),
        /// A document that has never been saved.
        Untitled => (
            "未命名",
            "Untitled",
            "無題",
            "Senza titolo",
            "Unbenannt",
            "Sans titre",
            "Sin título",
            "Без имени",
            "Sem título",
        ),
        /// The save-as prompt's suggested file name, joined to its directory
        /// by the app. Only the name is translated; the directory is a path.
        UntitledFile => (
            "未命名.txt",
            "untitled.txt",
            "無題.txt",
            "senza-titolo.txt",
            "unbenannt.txt",
            "sans-titre.txt",
            "sin-titulo.txt",
            "bez-imeni.txt",
            "sem-titulo.txt",
        ),
        /// The rail's heading, the design's `.ed-rail-head`.
        Explorer => (
            "资源管理器",
            "Explorer",
            "エクスプローラー",
            "Esplora risorse",
            "Explorer",
            "Explorateur",
            "Explorador",
            "Проводник",
            "Explorador",
        ),
        /// The rail's empty state: the root directory has no visible entries.
        EmptyFolder => (
            "目录为空",
            "Folder is empty",
            "フォルダーは空です",
            "La cartella è vuota",
            "Der Ordner ist leer",
            "Le dossier est vide",
            "La carpeta está vacía",
            "Папка пуста",
            "A pasta está vazia",
        ),
        /// The tab's and status bar's saved state.
        Saved => (
            "已保存",
            "Saved",
            "保存済み",
            "Salvato",
            "Gespeichert",
            "Enregistré",
            "Guardado",
            "Сохранено",
            "Salvo",
        ),
        /// The tab's and status bar's unsaved state.
        Unsaved => (
            "未保存",
            "Unsaved",
            "未保存",
            "Non salvato",
            "Nicht gespeichert",
            "Non enregistré",
            "Sin guardar",
            "Не сохранено",
            "Não salvo",
        ),
        /// The open-path prompt's heading.
        OpenFile => (
            "打开文件",
            "Open file",
            "ファイルを開く",
            "Apri file",
            "Datei öffnen",
            "Ouvrir un fichier",
            "Abrir archivo",
            "Открыть файл",
            "Abrir arquivo",
        ),
        /// The save-as prompt's heading.
        SaveAs => (
            "另存为",
            "Save as",
            "名前を付けて保存",
            "Salva come",
            "Speichern unter",
            "Enregistrer sous",
            "Guardar como",
            "Сохранить как",
            "Salvar como",
        ),
        /// The find prompt's heading and the find bar's empty-query label.
        Find => (
            "查找",
            "Find",
            "検索",
            "Trova",
            "Suchen",
            "Rechercher",
            "Buscar",
            "Поиск",
            "Localizar",
        ),
        /// The find input's placeholder.
        SearchPlaceholder => (
            "搜索文本",
            "Search text",
            "テキストを検索",
            "Cerca testo",
            "Text suchen",
            "Rechercher du texte",
            "Buscar texto",
            "Искать текст",
            "Pesquisar texto",
        ),
        /// The path prompt's example path. It is an illustration only; the
        /// user types a real path.
        PathPlaceholder => (
            "/路径/文件.txt",
            "/path/to/file.txt",
            "/パス/ファイル.txt",
            "/percorso/file.txt",
            "/pfad/zur/datei.txt",
            "/chemin/vers/fichier.txt",
            "/ruta/al/archivo.txt",
            "/путь/к/файлу.txt",
            "/caminho/para/arquivo.txt",
        ),
        /// The path prompt's keyboard hint.
        ConfirmHint => (
            "回车确认 · Esc 取消",
            "Enter to confirm · Escape to cancel",
            "Enter で確定 · Esc でキャンセル",
            "Invio per confermare · Esc per annullare",
            "Enter zum Bestätigen · Esc zum Abbrechen",
            "Entrée pour confirmer · Échap pour annuler",
            "Intro para confirmar · Esc para cancelar",
            "Enter — подтвердить · Esc — отмена",
            "Enter para confirmar · Esc para cancelar",
        ),
        /// Status: `{}` is the opened path.
        Opened => (
            "已打开 {}",
            "Opened {}",
            "{} を開きました",
            "Aperto {}",
            "{} geöffnet",
            "{} ouvert",
            "{} abierto",
            "Открыт {}",
            "{} aberto",
        ),
        /// Status: `{}` is the path, `{}` the error.
        OpenFailed => (
            "无法打开 {}：{}",
            "Could not open {}: {}",
            "{} を開けませんでした：{}",
            "Impossibile aprire {}: {}",
            "{} konnte nicht geöffnet werden: {}",
            "Impossible d’ouvrir {} : {}",
            "No se pudo abrir {}: {}",
            "Не удалось открыть {}: {}",
            "Não foi possível abrir {}: {}",
        ),
        /// Status: `{}` is the saved path.
        SavedPath => (
            "已保存 {}",
            "Saved {}",
            "{} を保存しました",
            "Salvato {}",
            "{} gespeichert",
            "{} enregistré",
            "{} guardado",
            "Сохранён {}",
            "{} salvo",
        ),
        /// Status: `{}` is the error.
        SaveFailed => (
            "无法保存：{}",
            "Could not save: {}",
            "保存できませんでした：{}",
            "Impossibile salvare: {}",
            "Speichern fehlgeschlagen: {}",
            "Impossible d’enregistrer : {}",
            "No se pudo guardar: {}",
            "Не удалось сохранить: {}",
            "Não foi possível salvar: {}",
        ),
        /// Status: `{}` is the path, `{}` the error.
        SaveAsFailed => (
            "无法保存 {}：{}",
            "Could not save {}: {}",
            "{} を保存できませんでした：{}",
            "Impossibile salvare {}: {}",
            "{} konnte nicht gespeichert werden: {}",
            "Impossible d’enregistrer {} : {}",
            "No se pudo guardar {}: {}",
            "Не удалось сохранить {}: {}",
            "Não foi possível salvar {}: {}",
        ),
        /// Status: `{}` is the search text that matched nothing.
        NoMatches => (
            "没有找到“{}”",
            "No matches for “{}”",
            "「{}」に一致するものはありません",
            "Nessuna corrispondenza per «{}»",
            "Keine Treffer für „{}“",
            "Aucune correspondance pour « {} »",
            "No hay coincidencias para «{}»",
            "Нет совпадений для «{}»",
            "Nenhuma correspondência para “{}”",
        ),
        /// Status: `{}` is the number of matches. A count-first phrasing
        /// keeps every language grammatical for 1 and for many.
        MatchCount => (
            "匹配：{} 处",
            "Matches: {}",
            "一致：{} 件",
            "Corrispondenze: {}",
            "Treffer: {}",
            "Correspondances : {}",
            "Coincidencias: {}",
            "Совпадений: {}",
            "Correspondências: {}",
        ),
        /// The find bar's short label when the query matched nothing.
        NoMatchesShort => (
            "没有匹配",
            "No matches",
            "一致なし",
            "Nessuna corrispondenza",
            "Keine Treffer",
            "Aucune correspondance",
            "Sin coincidencias",
            "Нет совпадений",
            "Sem correspondências",
        ),
        /// Status bar: line, column and line count, in that order.
        ///
        /// The count uses a `lines: {}` / `строк: {}` form so singular and
        /// plural need no third catalogue row; the saved state is appended as
        /// its own complete string.
        StatusLine => (
            "第 {} 行，第 {} 列   {} 行",
            "Ln {}, Col {}   lines: {}",
            "{} 行、{} 列   {} 行",
            "Riga {}, Col {}   righe: {}",
            "Zeile {}, Spalte {}   Zeilen: {}",
            "Ligne {}, col. {}   lignes : {}",
            "Línea {}, col. {}   líneas: {}",
            "Строка {}, столбец {}   строк: {}",
            "Linha {}, col. {}   linhas: {}",
        ),
        /// The close-attempt warning: a modified buffer was not discarded.
        UnsavedChanges => (
            "有未保存的更改 — Ctrl+S 保存，Ctrl+Q 放弃",
            "Unsaved changes — Ctrl+S saves, Ctrl+Q discards",
            "未保存の変更があります — Ctrl+S で保存、Ctrl+Q で破棄",
            "Modifiche non salvate — Ctrl+S salva, Ctrl+Q scarta",
            "Nicht gespeicherte Änderungen — Ctrl+S speichern, Ctrl+Q verwerfen",
            "Modifications non enregistrées — Ctrl+S enregistrer, Ctrl+Q abandonner",
            "Cambios sin guardar — Ctrl+S guarda, Ctrl+Q descarta",
            "Есть несохранённые изменения — Ctrl+S сохранить, Ctrl+Q отменить",
            "Alterações não salvas — Ctrl+S salva, Ctrl+Q descarta",
        ),
    }
}
