# comp strings — ru

switcher-title = Переключение окон
switcher-release = Отпустите Alt для переключения

# L3 workspace overview and power failure labels
comp-power-failed-body = Подробности смотрите в системном журнале.
comp-overview-title = Рабочие пространства
comp-overview-footer = Esc — закрыть · Перетащите миниатюры · Нажмите на столбец для переключения
comp-overview-current = Текущее
comp-overview-empty = Пусто
comp-overview-window-count = {
    $count ->
        [one] { $count } окно
        [few] { $count } окна
        [many] { $count } окон
       *[other] { $count } окна
}
# B20 workspace management
comp-overview-add = + Новая область
comp-overview-added = Создана область { $index }
comp-overview-deleted = Область { $removed } удалена
comp-overview-deleted-moved = {
    $count ->
        [one] Область { $removed } удалена, { $count } окно перенесено в { $target }
        [few] Область { $removed } удалена, { $count } окна перенесены в { $target }
        [many] Область { $removed } удалена, { $count } окон перенесены в { $target }
       *[other] Область { $removed } удалена, { $count } окон перенесены в { $target }
}
comp-overview-renamed = Область { $index } переименована в «{ $name }»
comp-overview-name-cleared = Имя области { $index } сброшено
