use super::*;
use aurora_common::ipc::AppCrash;
use aurora_text::{Document, Position};

// app-crash.html .crash-dialog.expanded, .crash-details and .crash-stack.
pub(super) const WIDTH: i32 = 560;
pub(super) const HEIGHT: i32 = 420;
pub(super) const TOP: i32 = 86;
pub(super) const VIEW_HEIGHT: i32 = 220;
const INSET: i32 = 12;
const LINE_HEIGHT: i32 = 18;
const FONT_SIZE: f32 = 12.0;

pub(super) fn labels(language: i18n::Language) -> [&'static str; 5] {
    use i18n::Language::*;
    match language {
        ZhCn => [
            "展开堆栈",
            "收起堆栈",
            "全选",
            "复制",
            "此应用没有可用的堆栈。",
        ],
        En => [
            "Show stack",
            "Hide stack",
            "Select all",
            "Copy",
            "No stack trace is available for this app.",
        ],
        Ja => [
            "スタックを表示",
            "スタックを隠す",
            "すべて選択",
            "コピー",
            "スタックトレースはありません。",
        ],
        It => [
            "Mostra stack",
            "Nascondi stack",
            "Seleziona tutto",
            "Copia",
            "Nessuna traccia dello stack disponibile.",
        ],
        De => [
            "Stapel anzeigen",
            "Stapel ausblenden",
            "Alles auswählen",
            "Kopieren",
            "Keine Stapelspur verfügbar.",
        ],
        Fr => [
            "Afficher la pile",
            "Masquer la pile",
            "Tout sélectionner",
            "Copier",
            "Aucune trace de la pile disponible.",
        ],
        Es => [
            "Mostrar pila",
            "Ocultar pila",
            "Seleccionar todo",
            "Copiar",
            "No hay un seguimiento de pila disponible.",
        ],
        Ru => [
            "Показать стек",
            "Скрыть стек",
            "Выбрать всё",
            "Копировать",
            "Трассировка стека недоступна.",
        ],
        PtBr => [
            "Mostrar pilha",
            "Ocultar pilha",
            "Selecionar tudo",
            "Copiar",
            "Nenhum rastreamento de pilha disponível.",
        ],
    }
}

pub(super) struct Stack {
    pub report: AppCrash,
    pub expanded: bool,
    pub document: Document,
    rows: Vec<(usize, usize, usize)>,
    view: Region,
    column_width: f32,
    visible: usize,
    scroll: usize,
    dragging: bool,
}

impl Stack {
    pub(super) fn new(report: AppCrash, language: i18n::Language) -> Self {
        let signal = match i32::from(report.signal) {
            libc::SIGABRT => "SIGABRT",
            libc::SIGBUS => "SIGBUS",
            libc::SIGFPE => "SIGFPE",
            libc::SIGILL => "SIGILL",
            libc::SIGQUIT => "SIGQUIT",
            libc::SIGSEGV => "SIGSEGV",
            libc::SIGSYS => "SIGSYS",
            libc::SIGTRAP => "SIGTRAP",
            _ => "Signal",
        };
        let trace = if report.trace.is_empty() {
            labels(language)[4]
        } else {
            &report.trace
        };
        let document = Document::from_text(&format!("{signal} ({})\n{trace}", report.signal));
        Self {
            report,
            expanded: false,
            document,
            rows: Vec::new(),
            view: Region::new(0, 0, 0, 0),
            column_width: 1.0,
            visible: 0,
            scroll: 0,
            dragging: false,
        }
    }

    pub(super) fn paint(
        &mut self,
        canvas: &mut Canvas,
        text: &mut TextRenderer,
        theme: &Theme,
        view: Region,
    ) {
        self.view = view;
        self.column_width = text.monospace_advance(FONT_SIZE, "JetBrains Mono").max(1.0);
        let text_width = (view.width as i32 - 2 * INSET).max(1);
        let columns = (text_width as f32 / self.column_width).floor().max(1.0) as usize;
        self.rows.clear();
        for (index, line) in self.document.lines().iter().enumerate() {
            let count = line.chars().count();
            for start in (0..count.max(1)).step_by(columns) {
                self.rows.push((index, start, (start + columns).min(count)));
            }
        }
        let text_height = (view.height as i32 - 2 * INSET).max(1);
        self.visible = ((text_height + LINE_HEIGHT - 1) / LINE_HEIGHT) as usize;
        self.scroll = self
            .scroll
            .min(self.rows.len().saturating_sub(self.visible));

        canvas.fill_rounded_rect(
            view.x as f32,
            view.y as f32,
            view.width as f32,
            view.height as f32,
            8.0,
            color(theme.surface_2),
        );
        canvas.stroke_rounded_rect(
            view.x as f32,
            view.y as f32,
            view.width as f32,
            view.height as f32,
            8.0,
            color(theme.glass_border),
        );
        let x = view.x as i32 + INSET;
        let mut selection_color = theme.accent;
        // The prototype's textarea selects with a 35% accent overlay.
        selection_color[3] = 89;
        let selection = self.document.selection();
        for (row, &(line, start, end)) in self
            .rows
            .iter()
            .skip(self.scroll)
            .take(self.visible)
            .enumerate()
        {
            let row_top = row as i32 * LINE_HEIGHT;
            let y = view.y as i32 + INSET + row_top;
            let row_height = (text_height - row_top).min(LINE_HEIGHT);
            if let Some((a, b)) = selection
                && (a.line..=b.line).contains(&line)
            {
                let left = if a.line == line {
                    a.column.clamp(start, end)
                } else {
                    start
                };
                let right = if b.line == line {
                    b.column.clamp(start, end)
                } else {
                    end
                };
                let selected_x = x + ((left - start) as f32 * self.column_width).round() as i32;
                let selected_width =
                    ((right.saturating_sub(left)) as f32 * self.column_width).round() as i32;
                canvas.fill_rect(
                    selected_x,
                    y,
                    selected_width,
                    row_height,
                    color(selection_color),
                );
            }
            let line: String = self
                .document
                .line(line)
                .chars()
                .skip(start)
                .take(end - start)
                .collect();
            let bitmap = text.rasterize_styled(
                &line,
                TextStyle::new(FONT_SIZE, LINE_HEIGHT as f32, "JetBrains Mono"),
                theme.text_2,
                text_width as f32,
            );
            let rows = bitmap.height.min(row_height as u32);
            let bytes = (bitmap.width * rows * 4) as usize;
            canvas.blend_rgba(&bitmap.pixels[..bytes], bitmap.width, rows, x, y);
        }
        if self.rows.len() > self.visible {
            let track = view.height as i32 - 8;
            let thumb = (track * self.visible as i32 / self.rows.len() as i32).max(18);
            let offset =
                (track - thumb) * self.scroll as i32 / (self.rows.len() - self.visible) as i32;
            canvas.fill_rounded_rect(
                (view.x + view.width - 7.0) as f32,
                (view.y as i32 + 4 + offset) as f32,
                4.0,
                thumb as f32,
                2.0,
                color(theme.text_3),
            );
        }
    }

    pub(super) fn scroll(&mut self, rows: isize) {
        self.scroll = self
            .scroll
            .saturating_add_signed(rows)
            .min(self.rows.len().saturating_sub(self.visible));
    }

    pub(super) fn pointer(&mut self, event: &PointerEvent) -> bool {
        let (x, y) = event.position;
        let inside = self.view.contains(x, y);
        match event.kind {
            PointerEventKind::Axis { vertical, .. } if inside => {
                let lines = if vertical.discrete != 0 {
                    vertical.discrete
                } else {
                    vertical.absolute.signum() as i32
                };
                self.scroll(3 * lines as isize);
            }
            PointerEventKind::Press { button: 0x110, .. } if inside => {
                self.dragging = true;
                self.set_caret(x, y, false);
            }
            PointerEventKind::Motion { .. } if self.dragging => {
                if y < self.view.y {
                    self.scroll(-1);
                }
                if y >= self.view.y + self.view.height {
                    self.scroll(1);
                }
                self.set_caret(x, y, true);
            }
            PointerEventKind::Release { button: 0x110, .. } | PointerEventKind::Leave { .. }
                if self.dragging =>
            {
                self.dragging = false
            }
            _ => return false,
        }
        true
    }

    fn set_caret(&mut self, x: f64, y: f64, extend: bool) {
        let row = ((y - self.view.y - f64::from(INSET)) / f64::from(LINE_HEIGHT)) as usize;
        let column =
            ((x - self.view.x - f64::from(INSET)) / f64::from(self.column_width)).round() as usize;
        if let Some(&(line, start, end)) = self.rows.get(
            (self.scroll + row.min(self.visible.saturating_sub(1)))
                .min(self.rows.len().saturating_sub(1)),
        ) {
            self.document
                .set_caret(Position::new(line, (start + column).min(end)), extend);
        }
    }
}
