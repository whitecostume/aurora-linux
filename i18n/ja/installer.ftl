# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = ローカルアプリ · { $kind }
installer-phase-metadata = アプリ情報を読み取り中
installer-phase-register = アプリを登録中
installer-progress-copied = { $percent }% コピー済み · 現在のアカウントにインストール

installer-checking-title = ファイルを確認中
installer-checking-description = 種類とサイズを読み取っています。アプリは起動しません。
installer-checking-status = ローカルファイルを読み取り中
installer-checking-detail = 確認後にインストールを選択できます。
installer-checking-secondary = キャンセル
installer-checking-primary = 確認中

installer-confirm-title = アプリをインストールしますか？
installer-confirm-description = 信頼できる提供元のアプリのみインストールしてください。アプリは自動起動しません。
installer-confirm-status = 現在のアカウントにインストール
installer-confirm-detail = ランチャーに追加されます。ネットワークとファイルの権限はシステムが管理します。
installer-confirm-secondary = キャンセル
installer-confirm-primary = インストール

installer-replace-title = 既存のアプリを置き換えますか？
installer-replace-description = 同名ファイルのアプリがインストール済みです。失敗した場合は元の版を保持します。
installer-replace-status = このアプリのみ置き換え
installer-replace-detail = 他のアプリとダウンロードした元のファイルは変更しません。
installer-replace-secondary = キャンセル
installer-replace-primary = 置き換える

installer-installing-title = アプリをインストール中
installer-installing-description = ローカルコピーを準備しています。このウィンドウを開いたままにしてください。
installer-installing-status = アプリをコピー中
installer-installing-secondary = キャンセル
installer-installing-primary = インストール中

installer-success-title = インストール完了
installer-success-description = ランチャーに追加しました。元のダウンロードファイルは変更していません。
installer-success-status = 起動できます
installer-success-detail = アプリにはシステムの権限ポリシーが適用されます。
installer-success-secondary = 閉じる
installer-success-primary = アプリを開く

installer-error-title = インストールに失敗しました
installer-error-description = インストールを完了できませんでした。既存の版は変更していません。
installer-error-status = ファイルを確認して再試行
installer-error-detail = 無効なファイル、読み取り不可、または保存先に書き込めない可能性があります。
installer-error-secondary = 閉じる
installer-error-primary = 再試行

installer-cancel-confirm-title = インストールを中止しますか？
installer-cancel-confirm-description = 今回のインストールを停止します。既存の版は変更しません。
installer-cancel-confirm-status = インストールを一時停止中
installer-cancel-confirm-detail = 続行するか、中止して一時ファイルを削除してください。
installer-cancel-confirm-secondary = 続行
installer-cancel-confirm-primary = インストール中止

installer-cancelled-title = インストールを中止しました
installer-cancelled-description = 一時ファイルを削除しました。既存の版は変更していません。
installer-cancelled-status = 新しいアプリは未導入
installer-cancelled-detail = 再試行するか、このウィンドウを閉じてください。
installer-cancelled-secondary = 閉じる
installer-cancelled-primary = 再インストール

installer-flatpak-title = アプリインストーラー
installer-flatpak-runtime = ランタイム
installer-flatpak-permissions = 要求された権限
installer-flatpak-unknown = 権限はリモートパッケージで決まります。
installer-flatpak-none = プレビューに権限は表示されていません。
installer-flatpak-replace = 同じアプリとブランチはインストール済みです。更新するには確認してください。
installer-flatpak-installing = Flatpak と必要なランタイムをインストールしています。
installer-flatpak-resolve = 依存関係の確認中
installer-flatpak-download = ダウンロード中
installer-flatpak-deploy = 配置中
installer-flatpak-scope = 現在のアカウントにインストール
installer-flatpak-cancel-description = 配置処理中の可能性があります。確認すると中止を要求します。
installer-flatpak-cancel-detail = 導入済みの依存関係は残る場合があります。
installer-flatpak-cancel-status = インストールの中止
installer-flatpak-cancelled = Flatpak はインストールを中止しました。
installer-flatpak-cancelled-status = インストールを停止しました
installer-flatpak-cancelled-detail = 再試行するか、このウィンドウを閉じてください。
installer-flatpak-failed = Flatpak のインストールに失敗しました。
installer-flatpak-error = 詳細を確認して再試行
installer-flatpak-error-detail = 選択したパッケージをインストールできませんでした。
installer-flatpak-runtime-success = ランタイムをインストールしました。
installer-perm-network = ネットワーク
installer-perm-home = ホームフォルダーへのフルアクセス
installer-perm-wayland = Wayland ディスプレイ

installer-blocked-title = インストールできません
installer-blocked-description = この端末用の完全なパッケージと空き容量を確認してください。
installer-blocked-status = インストール前に解決が必要です
installer-blocked-architecture = 非対応の構成です。パッケージは { $pkg }、端末は { $host } です。
installer-blocked-damaged = パッケージが破損しています。再ダウンロードしてください。
installer-blocked-space = ディスク容量が不足しています。空きを確保してください。
