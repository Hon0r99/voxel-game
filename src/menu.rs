//! Главное меню: выбор, создание и удаление миров, настройки до входа в мир.
//!
//! Как и в hud.rs, раскладка каждого экрана — одна функция, общая для отрисовки и для
//! попадания курсора. Координаты — в пикселях интерфейса.

use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use winit::keyboard::KeyCode;

use crate::{
    app::WorldLaunch,
    hud::{
        self, BUTTON_GAP, BUTTON_HEIGHT, Button, ButtonRow, ColumnTitles, INK, INK_FADED, INK_RED, PAPER_LIGHT,
        Rect,
    },
    renderer::{Color, UiBuilder, has_glyph},
    settings::{SettingChange, Settings},
    storage::{self, WorldSummary},
    world::noise::SplitMix64,
};

/// Заголовок главного экрана.
const TITLE: &str = "VOXEL ENGINE";
const TITLE_SCALE: f32 = 3.0;
/// Ширина колонки кнопок главного экрана и настроек.
const COLUMN_WIDTH: f32 = 200.0;
/// Список миров: ширина и высота строки.
const LIST_WIDTH: f32 = 320.0;
const LIST_ROW: f32 = 24.0;
/// Поля ввода на экране создания мира.
const FORM_WIDTH: f32 = 240.0;
const FIELD_HEIGHT: f32 = 18.0;
const MAX_NAME: usize = 32;
const MAX_SEED: usize = 32;
const MAX_ADDRESS: usize = 64;
const MAX_PLAYER_NAME: usize = 16;
/// Два клика по миру быстрее этого — вход в мир.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

const ROW_SELECTED: Color = [0.62, 0.5, 0.32, 0.35];
const ROW_HOVER: Color = [1.0, 0.97, 0.85, 0.35];
/// Поле ввода — светлее листа, утоплено.
const FIELD: Color = [0.96, 0.92, 0.8, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Main,
    Worlds,
    Create,
    /// Подтверждение удаления выбранного мира.
    Delete,
    Settings,
    /// Сетевая игра: адрес сервера и имя игрока.
    Join,
    /// Идёт подключение к серверу (в фоновом потоке) — можно отменить.
    Connecting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Seed,
    Address,
    PlayerName,
}

/// Что сделать по кнопке.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Open(Page),
    Quit,
    Play,
    Create,
    ConfirmDelete,
    ToggleMode,
    Focus(Field),
    Setting(SettingChange),
    Join,
    CancelJoin,
}

/// Что меню просит у приложения.
#[derive(Debug, PartialEq)]
pub enum MenuRequest {
    None,
    Play(WorldLaunch),
    /// Войти на сервер по адресу под именем (оба запоминаются в настройках).
    Join {
        address: String,
        name: String,
    },
    /// Прервать начатое подключение к серверу.
    CancelJoin,
    Setting(SettingChange),
    Quit,
}

pub struct Menu {
    saves: PathBuf,
    page: Page,
    worlds: Vec<WorldSummary>,
    selected: Option<usize>,
    /// Первая видимая строка списка миров.
    scroll: usize,
    /// Последний клик по строке списка — для двойного клика.
    last_click: Option<(usize, Instant)>,
    name: String,
    seed: String,
    creative: bool,
    /// Поля сетевой игры.
    address: String,
    player_name: String,
    focus: Field,
    /// Сообщение об ошибке (не удалось удалить мир, войти на сервер).
    error: Option<String>,
    opened: Instant,
}

/// Раскладка экрана выбора мира.
struct WorldsLayout {
    list: Rect,
    /// Сколько строк помещается в список.
    rows: usize,
    buttons: Vec<Button<Action>>,
}

/// Раскладка экрана создания мира и экрана сетевой игры: два поля и кнопки.
struct CreateLayout {
    name: Rect,
    seed: Rect,
    buttons: Vec<Button<Action>>,
}

impl Menu {
    pub fn new(saves: PathBuf) -> Self {
        let mut menu = Self {
            saves,
            page: Page::Main,
            worlds: Vec::new(),
            selected: None,
            scroll: 0,
            last_click: None,
            name: String::new(),
            seed: String::new(),
            creative: false,
            address: String::new(),
            player_name: String::new(),
            focus: Field::Name,
            error: None,
            opened: Instant::now(),
        };
        menu.refresh_worlds();
        menu
    }

    /// Перечитывает каталог сохранений; выбор — самый недавний мир.
    fn refresh_worlds(&mut self) {
        self.worlds = storage::list_worlds(&self.saves);
        self.selected = (!self.worlds.is_empty()).then_some(0);
        self.scroll = 0;
    }

    fn open(&mut self, page: Page) {
        self.error = None;
        match page {
            Page::Worlds => self.refresh_worlds(),
            Page::Create => {
                self.name = "Новый мир".into();
                self.seed.clear();
                self.creative = false;
                self.focus = Field::Name;
            }
            Page::Join => self.focus = Field::Address,
            _ => {}
        }
        self.page = page;
    }

    /// Поля сетевой игры — из настроек (последний сервер и имя).
    pub fn set_network(&mut self, settings: &Settings) {
        self.address = settings.server_address.clone();
        self.player_name = settings.player_name.clone();
    }

    /// Экран «Подключение…», пока приложение входит на сервер `address`.
    pub fn show_connecting(&mut self, address: &str) {
        self.open(Page::Connecting);
        self.address = address.to_string();
    }

    /// Подключение отменено: обратно к экрану сетевой игры.
    fn cancel_join(&mut self) -> MenuRequest {
        self.open(Page::Join);
        MenuRequest::CancelJoin
    }

    /// Открыть экран сетевой игры с сообщением (не удалось войти, сервер отключил).
    pub fn show_join_error(&mut self, error: impl Into<String>) {
        self.open(Page::Join);
        self.error = Some(error.into());
    }

    fn join(&mut self) -> MenuRequest {
        let address = self.address.trim().to_string();
        let name = self.player_name.trim().to_string();
        if address.is_empty() {
            self.error = Some("Введите адрес сервера".into());
            self.focus = Field::Address;
            return MenuRequest::None;
        }
        if !crate::server::valid_name(&name) {
            self.error = Some("Имя - до 16 букв, цифр, _ и -".into());
            self.focus = Field::PlayerName;
            return MenuRequest::None;
        }
        self.error = None;
        MenuRequest::Join { address, name }
    }

    fn selected_world(&self) -> Option<&WorldSummary> {
        self.selected.and_then(|index| self.worlds.get(index))
    }

    fn play_selected(&self) -> MenuRequest {
        let Some(world) = self.selected_world() else {
            return MenuRequest::None;
        };
        MenuRequest::Play(WorldLaunch {
            dir: world.dir.clone(),
            // Seed берётся из сохранения; без метаданных — из названия, как у введённого текста.
            seed: world
                .meta
                .as_ref()
                .map_or_else(|| parse_seed(&world.name), |meta| meta.seed),
            seed_explicit: false,
            creative: false,
            flat: false,
        })
    }

    fn create_world(&self) -> MenuRequest {
        let dir = self
            .saves
            .join(storage::new_world_dir_name(&self.saves, &self.name));
        MenuRequest::Play(WorldLaunch {
            dir,
            seed: parse_seed(&self.seed),
            seed_explicit: true,
            creative: self.creative,
            flat: false,
        })
    }

    fn delete_selected(&mut self) {
        let Some(world) = self.selected_world() else {
            return;
        };
        let result = storage::delete_world(&world.dir);
        let name = world.name.clone();
        self.open(Page::Worlds);
        match result {
            Ok(()) => tracing::info!(world = name, "Мир удалён"),
            Err(err) => {
                tracing::error!(world = name, "Не удалось удалить мир: {err}");
                self.error = Some(format!("Не удалось удалить {name}"));
            }
        }
    }

    fn apply(&mut self, action: Action) -> MenuRequest {
        match action {
            Action::Open(page) => self.open(page),
            Action::Quit => return MenuRequest::Quit,
            Action::Play => return self.play_selected(),
            Action::Create => return self.create_world(),
            Action::ConfirmDelete => self.delete_selected(),
            Action::ToggleMode => self.creative = !self.creative,
            Action::Focus(field) => self.focus = field,
            Action::Setting(change) => return MenuRequest::Setting(change),
            Action::Join => return self.join(),
            Action::CancelJoin => return self.cancel_join(),
        }
        MenuRequest::None
    }

    /// Кнопки текущего экрана.
    fn buttons(&self, size: (f32, f32), settings: &Settings) -> Vec<Button<Action>> {
        match self.page {
            Page::Main => main_buttons(size),
            Page::Settings => settings_buttons(size, settings),
            Page::Worlds => self.worlds_layout(size).buttons,
            Page::Create => self.create_layout(size).buttons,
            Page::Delete => delete_buttons(size),
            Page::Join => self.join_layout(size).buttons,
            Page::Connecting => connecting_buttons(size),
        }
    }

    /// Под точкой кнопка (для звука нажатия) — та же раскладка, что у `click`.
    pub fn is_button(&self, size: (f32, f32), settings: &Settings, point: (f32, f32)) -> bool {
        hud::button_at(&self.buttons(size, settings), point).is_some()
    }

    pub fn click(
        &mut self,
        size: (f32, f32),
        settings: &Settings,
        point: (f32, f32),
    ) -> MenuRequest {
        if let Some(action) = hud::button_at(&self.buttons(size, settings), point) {
            return self.apply(action);
        }
        if self.page == Page::Worlds {
            let layout = self.worlds_layout(size);
            if let Some(index) = self.row_at(&layout, point) {
                let now = Instant::now();
                let double = self.last_click.is_some_and(|(last, at)| {
                    last == index && now.duration_since(at) < DOUBLE_CLICK
                });
                self.selected = Some(index);
                self.last_click = (!double).then_some((index, now));
                if double {
                    return self.play_selected();
                }
            }
        }
        MenuRequest::None
    }

    /// Колесо мыши: прокрутка списка миров.
    pub fn scroll(&mut self, size: (f32, f32), steps: i32) {
        if self.page != Page::Worlds {
            return;
        }
        let rows = self.worlds_layout(size).rows;
        let max = self.worlds.len().saturating_sub(rows);
        self.scroll = self.scroll.saturating_add_signed(steps as isize).min(max);
    }

    /// Клавиша и введённый ею текст.
    pub fn key(&mut self, size: (f32, f32), code: KeyCode, text: Option<&str>) -> MenuRequest {
        match (self.page, code) {
            (Page::Main, _) => {}
            (Page::Connecting, KeyCode::Escape) => return self.cancel_join(),
            (Page::Connecting, _) => {}
            (Page::Worlds | Page::Settings | Page::Join, KeyCode::Escape) => {
                self.open(Page::Main);
            }
            (Page::Join, KeyCode::Enter | KeyCode::NumpadEnter) => return self.join(),
            (Page::Join, KeyCode::Tab) => {
                self.focus = match self.focus {
                    Field::Address => Field::PlayerName,
                    _ => Field::Address,
                };
            }
            (Page::Join, KeyCode::Backspace) => {
                self.field_mut().pop();
            }
            (Page::Join, _) => {
                if let Some(text) = text {
                    self.type_text(text);
                }
            }
            (Page::Create | Page::Delete, KeyCode::Escape) => self.open(Page::Worlds),
            (Page::Worlds, KeyCode::Enter | KeyCode::NumpadEnter) => return self.play_selected(),
            (Page::Worlds, KeyCode::Delete | KeyCode::Backspace) if self.selected.is_some() => {
                self.open(Page::Delete);
            }
            (Page::Worlds, KeyCode::ArrowUp | KeyCode::ArrowDown) if !self.worlds.is_empty() => {
                let last = self.worlds.len() - 1;
                let index = match (self.selected, code) {
                    (None, _) => 0,
                    (Some(index), KeyCode::ArrowUp) => index.saturating_sub(1),
                    (Some(index), _) => (index + 1).min(last),
                };
                self.selected = Some(index);
                // Выбранная строка остаётся видимой.
                let rows = self.worlds_layout(size).rows.max(1);
                self.scroll = self.scroll.clamp(index.saturating_sub(rows - 1), index);
            }
            (Page::Delete, KeyCode::Enter | KeyCode::NumpadEnter) => self.delete_selected(),
            (Page::Create, KeyCode::Enter | KeyCode::NumpadEnter) => return self.create_world(),
            (Page::Create, KeyCode::Tab) => {
                self.focus = match self.focus {
                    Field::Name => Field::Seed,
                    _ => Field::Name,
                };
            }
            (Page::Create, KeyCode::Backspace) => {
                self.field_mut().pop();
            }
            (Page::Create, _) => {
                if let Some(text) = text {
                    self.type_text(text);
                }
            }
            _ => {}
        }
        MenuRequest::None
    }

    fn field_mut(&mut self) -> &mut String {
        match self.focus {
            Field::Name => &mut self.name,
            Field::Seed => &mut self.seed,
            Field::Address => &mut self.address,
            Field::PlayerName => &mut self.player_name,
        }
    }

    /// Ввод в поле в фокусе: только символы, которые умеет рисовать шрифт.
    fn type_text(&mut self, text: &str) {
        let (limit, spaces) = match self.focus {
            Field::Name => (MAX_NAME, true),
            Field::Seed => (MAX_SEED, true),
            Field::Address => (MAX_ADDRESS, false),
            Field::PlayerName => (MAX_PLAYER_NAME, false),
        };
        let field = self.field_mut();
        for c in text.chars() {
            if field.chars().count() >= limit {
                break;
            }
            if (c == ' ' && spaces) || (c != ' ' && !c.is_control() && has_glyph(c)) {
                field.push(c);
            }
        }
    }

    fn worlds_layout(&self, size: (f32, f32)) -> WorldsLayout {
        let half = ((LIST_WIDTH - 8.0) / 2.0).floor();
        let left = ((size.0 - LIST_WIDTH) / 2.0).floor();
        let right = left + LIST_WIDTH - half;
        // Поля листа вокруг списка и кнопок помещаются в окно.
        let bottom = size.1 - 14.0 - BUTTON_HEIGHT;
        let upper = bottom - BUTTON_HEIGHT - BUTTON_GAP;
        let top = 38.0;
        let list = Rect {
            x: left,
            y: top,
            w: LIST_WIDTH,
            h: (upper - 8.0 - top).max(LIST_ROW + 4.0),
        };
        let rect = |x, y| Rect {
            x,
            y,
            w: half,
            h: BUTTON_HEIGHT,
        };
        let chosen = self.selected.is_some();
        WorldsLayout {
            rows: ((list.h - 4.0) / LIST_ROW).floor() as usize,
            list,
            buttons: vec![
                Button::new(rect(left, upper), "Играть", Action::Play).enabled(chosen),
                Button::new(
                    rect(right, upper),
                    "Создать мир",
                    Action::Open(Page::Create),
                ),
                Button::new(rect(left, bottom), "Удалить", Action::Open(Page::Delete))
                    .enabled(chosen),
                Button::new(rect(right, bottom), "Назад", Action::Open(Page::Main)),
            ],
        }
    }

    /// Строка списка (индекс мира) под точкой.
    fn row_at(&self, layout: &WorldsLayout, point: (f32, f32)) -> Option<usize> {
        (0..layout.rows)
            .map(|row| self.scroll + row)
            .take_while(|&index| index < self.worlds.len())
            .find(|&index| row_rect(layout, index - self.scroll).contains(point))
    }

    fn create_layout(&self, size: (f32, f32)) -> CreateLayout {
        // Сверху вниз: подпись и поле названия, подпись и поле seed, режим, папка, кнопки.
        let height = 2.0 * (10.0 + FIELD_HEIGHT + 8.0) + BUTTON_HEIGHT + 24.0 + BUTTON_HEIGHT;
        let x = ((size.0 - FORM_WIDTH) / 2.0).floor();
        let top = ((size.1 - height) / 2.0).floor() + 6.0;
        let field = |y| Rect {
            x,
            y,
            w: FORM_WIDTH,
            h: FIELD_HEIGHT,
        };
        let name = field(top + 10.0);
        let seed = field(name.y + FIELD_HEIGHT + 18.0);
        let mode_y = seed.y + FIELD_HEIGHT + 8.0;
        let buttons_y = mode_y + BUTTON_HEIGHT + 24.0;
        let half = ((FORM_WIDTH - 8.0) / 2.0).floor();
        let mode = if self.creative {
            "Режим: творческий"
        } else {
            "Режим: выживание"
        };
        let button = |x, y, w| Rect {
            x,
            y,
            w,
            h: BUTTON_HEIGHT,
        };
        CreateLayout {
            buttons: vec![
                Button::new(name, "", Action::Focus(Field::Name)),
                Button::new(seed, "", Action::Focus(Field::Seed)),
                Button::new(button(x, mode_y, FORM_WIDTH), mode, Action::ToggleMode),
                Button::new(button(x, buttons_y, half), "Создать мир", Action::Create),
                Button::new(
                    button(x + FORM_WIDTH - half, buttons_y, half),
                    "Отмена",
                    Action::Open(Page::Worlds),
                ),
            ],
            name,
            seed,
        }
    }

    /// Экран сетевой игры: поля адреса и имени, кнопки.
    fn join_layout(&self, size: (f32, f32)) -> CreateLayout {
        let height = 2.0 * (10.0 + FIELD_HEIGHT + 8.0) + 24.0 + BUTTON_HEIGHT;
        let x = ((size.0 - FORM_WIDTH) / 2.0).floor();
        let top = ((size.1 - height) / 2.0).floor() + 6.0;
        let field = |y| Rect {
            x,
            y,
            w: FORM_WIDTH,
            h: FIELD_HEIGHT,
        };
        let address = field(top + 10.0);
        let name = field(address.y + FIELD_HEIGHT + 18.0);
        let buttons_y = name.y + FIELD_HEIGHT + 24.0;
        let half = ((FORM_WIDTH - 8.0) / 2.0).floor();
        let button = |x, w| Rect {
            x,
            y: buttons_y,
            w,
            h: BUTTON_HEIGHT,
        };
        CreateLayout {
            buttons: vec![
                Button::new(address, "", Action::Focus(Field::Address)),
                Button::new(name, "", Action::Focus(Field::PlayerName)),
                Button::new(button(x, half), "Подключиться", Action::Join),
                Button::new(
                    button(x + FORM_WIDTH - half, half),
                    "Назад",
                    Action::Open(Page::Main),
                ),
            ],
            name: address,
            seed: name,
        }
    }

    pub fn draw(&self, ui: &mut UiBuilder, settings: &Settings, mouse: Option<(f32, f32)>) {
        let size = ui.size();
        ui.rect(0.0, 0.0, size.0, size.1, [0.08, 0.05, 0.02, 0.3]);
        match self.page {
            Page::Main => {
                let buttons = main_buttons(size);
                if let Some(content) = hud::union(buttons.iter().map(|button| button.rect)) {
                    hud::draw_sheet(ui, content, None);
                }
                // Название — крупно над листом, цветом бумаги с тенью.
                let title_y = buttons[0].rect.y - hud::SHEET_PADDING - 7.0 * TITLE_SCALE - 14.0;
                let width = UiBuilder::text_width(TITLE) * TITLE_SCALE;
                let x = ((size.0 - width) / 2.0).floor();
                ui.text_scaled(x, title_y.floor(), TITLE, PAPER_LIGHT, TITLE_SCALE);
                hud::draw_buttons(ui, &buttons, mouse);
            }
            Page::Settings => {
                let (buttons, titles) = settings_page(size, settings);
                hud::draw_settings_page(ui, &buttons, &titles, mouse);
            }
            Page::Worlds => self.draw_worlds(ui, mouse),
            Page::Create => self.draw_create(ui, mouse),
            Page::Join => self.draw_join(ui, mouse),
            Page::Connecting => {
                let buttons = connecting_buttons(size);
                draw_sheet_above(ui, &buttons, 22.0, None);
                // Точки бегут, пока поток подключения ждёт ответа.
                let dots = ".".repeat(1 + (self.opened.elapsed().as_millis() / 400 % 3) as usize);
                let text = format!("Подключение к {}{dots}", self.address);
                hud::draw_centered(ui, buttons[0].rect.y - 18.0, &text, INK);
                hud::draw_buttons(ui, &buttons, mouse);
            }
            Page::Delete => {
                let buttons = delete_buttons(size);
                draw_sheet_above(ui, &buttons, 36.0, Some("Удаление мира"));
                let y = buttons[0].rect.y;
                let name = self
                    .selected_world()
                    .map_or("", |world| world.name.as_str());
                hud::draw_centered(ui, y - 34.0, &format!("Удалить мир {name}?"), INK);
                hud::draw_centered(ui, y - 22.0, "Все постройки пропадут навсегда.", INK_RED);
                hud::draw_buttons(ui, &buttons, mouse);
            }
        }
    }

    fn draw_worlds(&self, ui: &mut UiBuilder, mouse: Option<(f32, f32)>) {
        let layout = self.worlds_layout(ui.size());
        let list = layout.list;
        let content = hud::union(
            std::iter::once(list).chain(layout.buttons.iter().map(|button| button.rect)),
        );
        if let Some(content) = content {
            hud::draw_sheet(ui, content, Some("Выбор мира"));
        }
        // Список — утопленное окошко на листе.
        ui.rect(list.x, list.y, list.w, list.h, [0.8, 0.71, 0.54, 1.0]);
        ui.frame(list.x, list.y, list.w, list.h, 1.0, INK_FADED);

        if self.worlds.is_empty() {
            let y = list.y + list.h / 2.0 - 10.0;
            hud::draw_centered(ui, y, "Миров пока нет", INK_FADED);
            hud::draw_centered(ui, y + 12.0, "Создайте новый", INK_FADED);
        }
        let hovered = mouse.and_then(|point| self.row_at(&layout, point));
        let now = SystemTime::now();
        for row in 0..layout.rows {
            let index = self.scroll + row;
            let Some(world) = self.worlds.get(index) else {
                break;
            };
            let rect = row_rect(&layout, row);
            if self.selected == Some(index) {
                ui.rect(rect.x, rect.y, rect.w, rect.h, ROW_SELECTED);
                ui.frame(rect.x, rect.y, rect.w, rect.h, 1.0, INK);
            } else if hovered == Some(index) {
                ui.rect(rect.x, rect.y, rect.w, rect.h, ROW_HOVER);
            }
            let name_color = if self.selected == Some(index) {
                INK_RED
            } else {
                INK
            };
            ui.text(rect.x + 5.0, rect.y + 4.0, &world.name, name_color);
            ui.text(
                rect.x + 5.0,
                rect.y + 14.0,
                &world_details(world, now),
                INK_FADED,
            );
        }
        // Полоса прокрутки, если миры не помещаются.
        if self.worlds.len() > layout.rows && layout.rows > 0 {
            let track = list.h - 4.0;
            let thumb = (track * layout.rows as f32 / self.worlds.len() as f32).max(6.0);
            let max_scroll = (self.worlds.len() - layout.rows) as f32;
            let y = list.y + 2.0 + (track - thumb) * self.scroll as f32 / max_scroll;
            ui.rect(list.x + list.w - 4.0, y.floor(), 2.0, thumb.floor(), INK_FADED);
        }
        if let Some(error) = &self.error {
            hud::draw_centered(ui, list.y + list.h + 1.0, error, INK_RED);
        }
        hud::draw_buttons(ui, &layout.buttons, mouse);
    }

    fn draw_join(&self, ui: &mut UiBuilder, mouse: Option<(f32, f32)>) {
        let layout = self.join_layout(ui.size());
        draw_form_sheet(ui, &layout, "Сетевая игра");
        self.draw_fields(
            ui,
            [
                (
                    layout.name,
                    "Адрес сервера (порт - 24680)",
                    &self.address,
                    Field::Address,
                ),
                (
                    layout.seed,
                    "Имя игрока",
                    &self.player_name,
                    Field::PlayerName,
                ),
            ],
        );
        if let Some(error) = &self.error {
            let y = layout.buttons[2].rect.y + BUTTON_HEIGHT + 8.0;
            hud::draw_centered(ui, y, error, INK_RED);
        }
        hud::draw_buttons(ui, &layout.buttons[2..], mouse);
    }

    fn draw_create(&self, ui: &mut UiBuilder, mouse: Option<(f32, f32)>) {
        let layout = self.create_layout(ui.size());
        draw_form_sheet(ui, &layout, "Новый мир");
        self.draw_fields(
            ui,
            [
                (layout.name, "Название", &self.name, Field::Name),
                (
                    layout.seed,
                    "Seed (пусто - случайный)",
                    &self.seed,
                    Field::Seed,
                ),
            ],
        );
        let folder = storage::new_world_dir_name(&self.saves, &self.name);
        let [_, _, mode, ..] = &layout.buttons[..] else {
            return;
        };
        ui.text(
            mode.rect.x,
            mode.rect.y + BUTTON_HEIGHT + 8.0,
            &format!("Папка: saves/{folder}"),
            INK_FADED,
        );
        // Поля ввода рисуются выше, кнопками они только ловят клик.
        hud::draw_buttons(ui, &layout.buttons[2..], mouse);
    }

    /// Поля ввода с подписями; у поля в фокусе — мигающий курсор.
    fn draw_fields(&self, ui: &mut UiBuilder, fields: [(Rect, &str, &String, Field); 2]) {
        let caret = (self.opened.elapsed().as_millis() / 500).is_multiple_of(2);
        for (rect, label, text, field) in fields {
            ui.text(rect.x, rect.y - 10.0, label, INK_FADED);
            let focused = self.focus == field;
            ui.rect(rect.x, rect.y, rect.w, rect.h, FIELD);
            ui.frame(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                1.0,
                if focused { INK } else { INK_FADED },
            );
            // Тень внутри поля сверху — утоплено в лист.
            ui.rect(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, 1.0, [0.6, 0.5, 0.34, 0.6]);
            // Длинный текст прокручивается: виден конец.
            let fits = ((rect.w - 10.0) / 6.0) as usize;
            let shown: String = {
                let count = text.chars().count();
                text.chars().skip(count.saturating_sub(fits - 1)).collect()
            };
            let ty = rect.y + ((rect.h - UiBuilder::LINE_HEIGHT) / 2.0).floor();
            ui.text(rect.x + 4.0, ty, &shown, INK);
            if focused && caret {
                let cx = rect.x + 4.0 + UiBuilder::text_width(&shown) + 1.0;
                ui.rect(cx, ty, 1.0, UiBuilder::LINE_HEIGHT, INK);
            }
        }
    }
}

fn row_rect(layout: &WorldsLayout, row: usize) -> Rect {
    Rect {
        x: layout.list.x + 2.0,
        y: layout.list.y + 2.0 + row as f32 * LIST_ROW,
        w: layout.list.w - 8.0,
        h: LIST_ROW,
    }
}

/// Колонка кнопок по центру экрана, чуть ниже середины (над ней заголовок).
fn centered_column(size: (f32, f32), rows: Vec<ButtonRow<Action>>) -> Vec<Button<Action>> {
    let total = hud::column_height(rows.len());
    let x = ((size.0 - COLUMN_WIDTH) / 2.0).floor();
    let top = ((size.1 - total) / 2.0).floor() + 16.0;
    hud::button_column(rows, x, top, COLUMN_WIDTH)
}

fn main_buttons(size: (f32, f32)) -> Vec<Button<Action>> {
    centered_column(
        size,
        vec![
            (
                "Одиночная игра".into(),
                None,
                Some(Action::Open(Page::Worlds)),
            ),
            ("Сетевая игра".into(), None, Some(Action::Open(Page::Join))),
            ("Настройки".into(), None, Some(Action::Open(Page::Settings))),
            ("Выход".into(), None, Some(Action::Quit)),
        ],
    )
}

fn settings_page(
    size: (f32, f32),
    settings: &Settings,
) -> (Vec<Button<Action>>, ColumnTitles) {
    hud::settings_page(size, settings, Action::Setting, Action::Open(Page::Main))
}

fn settings_buttons(size: (f32, f32), settings: &Settings) -> Vec<Button<Action>> {
    settings_page(size, settings).0
}

/// Лист вокруг кнопок с местом `above` над ними под текст.
fn draw_sheet_above(ui: &mut UiBuilder, buttons: &[Button<Action>], above: f32, title: Option<&str>) {
    if let Some(content) = hud::union(buttons.iter().map(|button| button.rect)) {
        let content = Rect {
            y: content.y - above,
            h: content.h + above,
            ..content
        };
        hud::draw_sheet(ui, content, title);
    }
}

/// Лист формы (создание мира, сетевая игра): поля с подписями над ними и кнопки.
fn draw_form_sheet(ui: &mut UiBuilder, layout: &CreateLayout, title: &str) {
    if let Some(content) = hud::union(layout.buttons.iter().map(|button| button.rect)) {
        // Подпись первого поля — над ним.
        let content = Rect {
            y: content.y - 12.0,
            h: content.h + 12.0 + 12.0,
            ..content
        };
        hud::draw_sheet(ui, content, Some(title));
    }
}

fn connecting_buttons(size: (f32, f32)) -> Vec<Button<Action>> {
    centered_column(size, vec![("Отмена".into(), None, Some(Action::CancelJoin))])
}

fn delete_buttons(size: (f32, f32)) -> Vec<Button<Action>> {
    centered_column(
        size,
        vec![
            ("Удалить".into(), None, Some(Action::ConfirmDelete)),
            ("Отмена".into(), None, Some(Action::Open(Page::Worlds))),
        ],
    )
}

/// Вторая строка мира в списке: seed, режим, когда играли.
fn world_details(world: &WorldSummary, now: SystemTime) -> String {
    let played = world
        .last_played
        .and_then(|time| now.duration_since(time).ok())
        .map_or_else(String::new, |elapsed| format!(" | {}", ago(elapsed)));
    match &world.meta {
        Some(meta) => {
            let mode = if meta.creative {
                "творческий"
            } else {
                "выживание"
            };
            format!("seed {} | {mode}{played}", meta.seed)
        }
        None => format!("нет данных мира{played}"),
    }
}

/// «5 мин назад» — без часового пояса, которого без внешних библиотек не узнать.
fn ago(elapsed: Duration) -> String {
    let minutes = elapsed.as_secs() / 60;
    match minutes {
        0 => "только что".into(),
        1..60 => format!("{minutes} мин назад"),
        60..1440 => format!("{} ч назад", minutes / 60),
        1440..43_200 => format!("{} дн назад", minutes / 1440),
        _ => format!("{} мес назад", minutes / 43_200),
    }
}

/// Seed из текста поля, как в Minecraft: число — как есть (отрицательное — его биты),
/// другой текст — хэш строки, пусто — случайный.
pub fn parse_seed(text: &str) -> u64 {
    let text = text.trim();
    if text.is_empty() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos() as u64);
        return SplitMix64(nanos).next();
    }
    if let Ok(seed) = text.parse::<u64>() {
        return seed;
    }
    if let Ok(seed) = text.parse::<i64>() {
        return seed as u64;
    }
    // FNV-1a: один и тот же текст — один и тот же мир на любой машине.
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Пример меню для PNG-превью в тестах рендерера.
#[cfg(test)]
pub fn draw_preview(ui: &mut UiBuilder, variant: usize) {
    use crate::storage::WorldMeta;
    use glam::Vec3;

    let mut menu = Menu::new(PathBuf::from("/nonexistent-saves"));
    let meta = |seed, creative| WorldMeta {
        seed,
        player_position: Vec3::ZERO,
        yaw: 0.0,
        pitch: 0.0,
        flying: false,
        creative,
        inventory: Default::default(),
        world_time: 0.0,
        health: 20.0,
        food: 20.0,
        spawn: Vec3::ZERO,
        bed: None,
        weather: None,
        flat: false,
    };
    let now = SystemTime::now();
    menu.worlds = [
        ("Мой мир", Some(meta(42, false)), 300),
        ("perf-bench", Some(meta(42, true)), 7_200),
        ("Горы", Some(meta(9_876_543_210, true)), 200_000),
        ("старый", None, 5_000_000),
    ]
    .into_iter()
    .map(|(name, meta, age)| WorldSummary {
        name: name.into(),
        dir: PathBuf::from(name),
        meta,
        last_played: now.checked_sub(Duration::from_secs(age)),
    })
    .collect();
    menu.selected = Some(0);
    let size = ui.size();
    let mouse = match variant {
        1 => {
            menu.page = Page::Worlds;
            let layout = menu.worlds_layout(size);
            let row = row_rect(&layout, 1);
            (row.x + 40.0, row.y + 8.0)
        }
        2 => {
            menu.page = Page::Create;
            menu.name = "Новый мир".into();
            menu.seed = "горы".into();
            (0.0, 0.0)
        }
        3 => {
            menu.page = Page::Settings;
            (0.0, 0.0)
        }
        _ => {
            let first = main_buttons(size)[0].rect;
            (first.x + 20.0, first.y + 8.0)
        }
    };
    menu.draw(ui, &Settings::default(), Some(mouse));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (640.0, 400.0);

    fn center(rect: Rect) -> (f32, f32) {
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    #[test]
    fn seeds_from_text_are_stable() {
        assert_eq!(parse_seed("42"), 42);
        assert_eq!(parse_seed(" -1 "), u64::MAX);
        assert_eq!(parse_seed("горы"), parse_seed("горы"));
        assert_ne!(parse_seed("горы"), parse_seed("реки"));
    }

    #[test]
    fn every_button_of_every_page_is_clickable() {
        let mut menu = Menu::new(PathBuf::from("/nonexistent-saves"));
        menu.worlds = vec![WorldSummary {
            name: "мир".into(),
            dir: PathBuf::from("/nonexistent-saves/мир"),
            meta: None,
            last_played: None,
        }];
        menu.selected = Some(0);
        let settings = Settings::default();
        for page in [
            Page::Main,
            Page::Worlds,
            Page::Create,
            Page::Delete,
            Page::Settings,
            Page::Join,
            Page::Connecting,
        ] {
            menu.page = page;
            let buttons = menu.buttons(SIZE, &settings);
            assert!(!buttons.is_empty());
            for button in &buttons {
                let rect = button.rect;
                assert!(rect.x >= 0.0 && rect.x + rect.w <= SIZE.0, "{page:?}");
                assert!(rect.y >= 0.0 && rect.y + rect.h <= SIZE.1, "{page:?}");
                assert_eq!(hud::button_at(&buttons, center(rect)), button.action);
            }
        }
    }

    #[test]
    fn world_rows_are_hit_and_double_click_plays() {
        let mut menu = Menu::new(PathBuf::from("/nonexistent-saves"));
        menu.worlds = (0..3)
            .map(|index| WorldSummary {
                name: format!("мир {index}"),
                dir: PathBuf::from(format!("/nonexistent-saves/{index}")),
                meta: None,
                last_played: None,
            })
            .collect();
        menu.page = Page::Worlds;
        let layout = menu.worlds_layout(SIZE);
        assert!(layout.rows >= 3);
        let point = center(row_rect(&layout, 2));
        let settings = Settings::default();
        assert_eq!(menu.click(SIZE, &settings, point), MenuRequest::None);
        assert_eq!(menu.selected, Some(2));
        let MenuRequest::Play(launch) = menu.click(SIZE, &settings, point) else {
            panic!("двойной клик должен открыть мир");
        };
        assert_eq!(launch.dir, PathBuf::from("/nonexistent-saves/2"));
    }

    #[test]
    fn typing_fills_the_focused_field() {
        let mut menu = Menu::new(PathBuf::from("/nonexistent-saves"));
        menu.open(Page::Create);
        menu.name.clear();
        menu.key(SIZE, KeyCode::KeyA, Some("Мир 1"));
        menu.key(SIZE, KeyCode::Tab, None);
        menu.key(SIZE, KeyCode::Digit1, Some("12\u{7f}3"));
        menu.key(SIZE, KeyCode::Backspace, None);
        assert_eq!(menu.name, "Мир 1");
        assert_eq!(menu.seed, "12");
        let MenuRequest::Play(launch) = menu.key(SIZE, KeyCode::Enter, None) else {
            panic!("Enter создаёт мир");
        };
        assert_eq!(launch.seed, 12);
        assert!(launch.seed_explicit);
    }
}
