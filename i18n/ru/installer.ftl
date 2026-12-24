# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = Локальное приложение · { $kind }
installer-phase-metadata = Чтение данных приложения
installer-phase-register = Регистрация приложения
installer-progress-copied = Скопировано { $percent }% · Установка для вашей учётной записи

installer-checking-title = Проверка файла
installer-checking-description = Чтение типа и размера файла. Приложение не будет запущено.
installer-checking-status = Чтение локального файла
installer-checking-detail = После проверки вы сможете подтвердить установку.
installer-checking-secondary = Отмена
installer-checking-primary = Проверка

installer-confirm-title = Установить приложение?
installer-confirm-description = Устанавливайте приложения только из надёжных источников. Установка не запускает приложение.
installer-confirm-status = Установка для вашей учётной записи
installer-confirm-detail = Приложение появится в меню запуска. Доступ к сети и файлам регулируется системой.
installer-confirm-secondary = Отмена
installer-confirm-primary = Установить

installer-replace-title = Заменить приложение?
installer-replace-description = Приложение с таким именем файла уже установлено. При ошибке текущая версия сохранится.
installer-replace-status = Заменить только это приложение
installer-replace-detail = Другие приложения и исходный файл останутся без изменений.
installer-replace-secondary = Отмена
installer-replace-primary = Заменить

installer-installing-title = Установка приложения
installer-installing-description = Подготовка локальной копии. Не закрывайте это окно.
installer-installing-status = Копирование приложения
installer-installing-secondary = Отмена
installer-installing-primary = Установка

installer-success-title = Установка завершена
installer-success-description = Приложение добавлено в меню запуска. Исходный файл не изменён.
installer-success-status = Готово к запуску
installer-success-detail = Приложение будет использовать системные разрешения.
installer-success-secondary = Закрыть
installer-success-primary = Открыть

installer-error-title = Ошибка установки
installer-error-description = Не удалось завершить установку. Предыдущая версия не изменена.
installer-error-status = Проверьте файл и повторите
installer-error-detail = Файл повреждён или недоступен, либо запись в папку установки запрещена.
installer-error-secondary = Закрыть
installer-error-primary = Повторить

installer-cancel-confirm-title = Отменить установку?
installer-cancel-confirm-description = Установка будет остановлена. Установленная версия сохранится.
installer-cancel-confirm-status = Установка приостановлена
installer-cancel-confirm-detail = Продолжите установку или отмените её и удалите временные файлы.
installer-cancel-confirm-secondary = Продолжить
installer-cancel-confirm-primary = Отменить

installer-cancelled-title = Установка отменена
installer-cancelled-description = Временные файлы удалены. Предыдущая версия не изменена.
installer-cancelled-status = Новое приложение не установлено
installer-cancelled-detail = Повторите попытку или закройте это окно.
installer-cancelled-secondary = Закрыть
installer-cancelled-primary = Повторить

installer-flatpak-title = Установка приложений
installer-flatpak-runtime = Среда выполнения
installer-flatpak-permissions = Запрошенные разрешения
installer-flatpak-unknown = Разрешения задаёт удалённый пакет.
installer-flatpak-none = В предпросмотре нет списка разрешений.
installer-flatpak-replace = Эта ветка уже установлена. Подтвердите обновление.
installer-flatpak-installing = Устанавливаются Flatpak и необходимая среда выполнения.
installer-flatpak-resolve = Поиск зависимостей
installer-flatpak-download = Загрузка
installer-flatpak-deploy = Развёртывание
installer-flatpak-scope = Установить для вашей учётной записи
installer-flatpak-cancel-description = Возможно, идёт развёртывание. Подтвердите запрос на остановку.
installer-flatpak-cancel-detail = Установленные зависимости могут остаться.
installer-flatpak-cancel-status = Отменить установку
installer-flatpak-cancelled = Flatpak остановил установку.
installer-flatpak-cancelled-status = Установка остановлена
installer-flatpak-cancelled-detail = Повторите попытку или закройте окно.
installer-flatpak-failed = Flatpak не смог завершить установку.
installer-flatpak-error = Проверьте сведения и повторите попытку
installer-flatpak-error-detail = Не удалось установить выбранный пакет.
installer-flatpak-runtime-success = Среда выполнения установлена.
installer-perm-network = Доступ к сети
installer-perm-home = Полный доступ к домашней папке
installer-perm-wayland = Дисплей Wayland

installer-blocked-title = Невозможно установить приложение
installer-blocked-description = Проверьте совместимость пакета и место на диске.
installer-blocked-status = Устраните проблемы перед установкой
installer-blocked-architecture = Несовместимая архитектура. Пакет: { $pkg }. Система: { $host }.
installer-blocked-damaged = Пакет неполный или повреждён. Скачайте его заново.
installer-blocked-space = Не хватает места на диске. Освободите место и повторите попытку.
