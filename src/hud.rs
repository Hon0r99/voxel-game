//! Экраны интерфейса: хотбар, инвентарь, палитра творческого режима, меню паузы, отладка.
//!
//! Раскладка задаётся функциями, общими для отрисовки и для попадания курсора, —
//! клик всегда приходится туда, где элемент нарисован. Координаты — в пикселях интерфейса.

use crate::{
    containers::{CHEST_SLOTS, FURNACE_FUEL, FURNACE_INPUT, FURNACE_OUTPUT},
    items::{
        ARMOR_SLOTS, ArmorSlot, HOTBAR_SLOTS, INVENTORY_SLOTS, Inventory, InventoryTarget, ItemId,
        ItemStack,
    },
    renderer::{Color, UiBuilder},
    settings::{SettingChange, Settings},
    simulation::weather::WeatherChange,
};

const SLOT: f32 = 20.0;
const ICON: f32 = 16.0;
const PANEL_PADDING: f32 = 8.0;
const TITLE_HEIGHT: f32 = 12.0;
/// Зазор между основной сеткой и хотбаром в окне инвентаря.
const HOTBAR_GAP: f32 = 6.0;

pub const WHITE: Color = [1.0, 1.0, 1.0, 1.0];
pub const GRAY: Color = [0.75, 0.75, 0.78, 1.0];
pub const YELLOW: Color = [1.0, 0.9, 0.4, 1.0];
pub const PANEL: Color = [0.1, 0.1, 0.12, 0.85];
const SLOT_BACKGROUND: Color = [0.0, 0.0, 0.0, 0.35];
const SLOT_BORDER: Color = [0.55, 0.55, 0.6, 0.9];
pub const DIM: Color = [0.0, 0.0, 0.0, 0.5];
const HOVER: Color = [1.0, 1.0, 1.0, 0.25];
const BUTTON: Color = [0.25, 0.25, 0.3, 0.95];
const BUTTON_HOVER: Color = [0.4, 0.4, 0.5, 0.95];
const BUTTON_DISABLED: Color = [0.18, 0.18, 0.21, 0.8];
const DISABLED_TEXT: Color = [0.45, 0.45, 0.48, 1.0];
const FLAME: Color = [1.0, 0.6, 0.15, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Playing,
    Inventory,
    Paused,
    Dead,
    /// Карта мира (творческий режим).
    Map,
    /// Ввод сообщения в чат.
    Chat,
}

/// Всё, что нужно интерфейсу на этот кадр.
pub struct HudView<'a> {
    pub screen: Screen,
    pub creative: bool,
    pub inventory: &'a Inventory,
    /// Стек «в руке» при перекладывании в инвентаре.
    pub cursor_stack: Option<ItemStack>,
    /// Курсор мыши в пикселях интерфейса, когда он не захвачен.
    pub mouse: Option<(f32, f32)>,
    /// Строки отладочной панели (F3); `None` — панель скрыта.
    pub debug_lines: Option<&'a [String]>,
    pub settings: &'a Settings,
    /// Непрозрачность названия выбранного предмета над хотбаром (0 — скрыто).
    pub selection_label: f32,
    /// Экран карты: масштаб, строится ли картинка, что под курсором.
    pub map: Option<MapHud<'a>>,
    /// Подсказка вместо названия предмета (режим, скорость полёта, время суток).
    pub notice: Option<&'a str>,
    /// Здоровье и сытость в половинках (0–20); `None` — творческий режим, полосы скрыты.
    pub vitals: Option<(u8, u8)>,
    /// Пузырьки воздуха (0–10) под водой; `None` — над водой.
    pub air: Option<u8>,
    /// Тепло и вода, если не полные (холод и жажда в походе).
    pub warmth: Option<u8>,
    pub water: Option<u8>,
    /// Непрозрачность красной вспышки после урона.
    pub damage_flash: f32,
    /// Затемнение экрана во сне и после пробуждения (0–1).
    pub sleep_fade: f32,
    /// Верх окна инвентаря: сетка крафта, сундук или печь; `None` — палитра творческого режима.
    pub station: Option<StationView>,
    /// Настройки погоды в меню паузы; `None` — не творческий режим.
    pub weather: Option<WeatherHud>,
    /// Сеть в меню паузы: `None` — игра на чужом сервере (строки нет), пусто — можно
    /// открыть свой мир для сети, иначе — адрес, по которому подключаются друзья.
    pub network: Option<String>,
    /// Строки чата снизу слева и их непрозрачность (старые гаснут).
    pub chat: Vec<(String, f32)>,
    /// Набираемое сообщение (экран чата).
    pub chat_input: Option<&'a str>,
    /// Имена других игроков над их головами: точка на экране и имя.
    pub name_tags: Vec<((f32, f32), String)>,
}

/// Что открыто в верхней части окна инвентаря.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Station {
    /// Сетка крафта 2×2 (инвентарь) или 3×3 (верстак).
    Craft(usize),
    Chest,
    Furnace,
}

/// Содержимое верхней части окна для отрисовки.
#[derive(Clone, Copy, Debug)]
pub enum StationView {
    Crafting(CraftingView),
    /// Сундук или бочка: слоты и заголовок окна (название блока).
    Chest([Option<ItemStack>; CHEST_SLOTS], &'static str),
    Furnace {
        slots: [Option<ItemStack>; 3],
        /// Сколько осталось гореть топливу и готовность предмета, 0..1.
        burn: f32,
        progress: f32,
    },
}

impl StationView {
    pub fn station(&self) -> Station {
        match self {
            Self::Crafting(crafting) => Station::Craft(crafting.size),
            Self::Chest(..) => Station::Chest,
            Self::Furnace { .. } => Station::Furnace,
        }
    }
}

/// Подписи экрана карты.
#[derive(Clone, Copy, Debug)]
pub struct MapHud<'a> {
    /// Блоков на пиксель картинки.
    pub scale: i32,
    /// Картинка ещё строится (показывается прежняя или ничего).
    pub building: bool,
    /// Описание точки под курсором.
    pub hover: Option<&'a str>,
    /// Творческий режим: клик — телепорт.
    pub creative: bool,
    /// Метки в пикселях картинки карты (`0..MAP_SIZE`).
    pub marks: &'a [(f32, f32, MapMark)],
    /// Подписи флажков там же; набираемая — с курсором.
    pub labels: &'a [MapLabel],
}

/// Подпись флажка на карте: точка флажка в пикселях картинки, текст, набирается ли.
#[derive(Clone, Debug, PartialEq)]
pub struct MapLabel {
    pub px: f32,
    pub py: f32,
    pub text: String,
    pub editing: bool,
}

/// Метка на карте.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapMark {
    /// Кровать — точка возрождения.
    Bed,
    /// Где игрок умер последний раз (вещи лежат там).
    Death,
    /// Флажок игрока.
    Flag,
    /// Костёр — стоянка.
    Camp,
    /// Стоянка спальника.
    Bedroll,
}

/// Квадрат картинки карты: по центру экрана, с местом под заголовок и подсказки.
pub fn map_rect(size: (f32, f32)) -> [f32; 4] {
    let side = (size.0.min(size.1 - 2.0 * (TITLE_HEIGHT + 16.0)) * 0.9).floor();
    [
        ((size.0 - side) / 2.0).floor(),
        ((size.1 - side) / 2.0).floor(),
        side,
        side,
    ]
}

/// Точка курсора в пикселях картинки карты (`0..map_size`), если она над картой.
pub fn map_pixel(size: (f32, f32), point: (f32, f32), map_size: u32) -> Option<(f32, f32)> {
    let [x, y, w, h] = map_rect(size);
    let inside = point.0 >= x && point.0 < x + w && point.1 >= y && point.1 < y + h;
    inside.then(|| {
        (
            (point.0 - x) / w * map_size as f32,
            (point.1 - y) / h * map_size as f32,
        )
    })
}

/// Подписи и рамка карты; сама картинка рисуется под интерфейсом (renderer/map_view.rs),
/// поэтому поверх неё здесь — только метка игрока.
fn draw_map(ui: &mut UiBuilder, size: (f32, f32), map: MapHud) {
    let [x, y, w, h] = map_rect(size);
    // Тёмные поля вокруг карты — без затемнения самой картинки.
    ui.rect(0.0, 0.0, size.0, y, DIM);
    ui.rect(0.0, y + h, size.0, size.1 - y - h, DIM);
    ui.rect(0.0, y, x, h, DIM);
    ui.rect(x + w, y, size.0 - x - w, h, DIM);
    ui.frame(x - 1.0, y - 1.0, w + 2.0, h + 2.0, 1.0, GRAY);
    let title = format!("Карта  {} блок/пикс.", map.scale);
    ui.text(x, y - TITLE_HEIGHT, &title, WHITE);
    if map.building {
        ui.text(
            x + w - UiBuilder::text_width("Строится..."),
            y - TITLE_HEIGHT,
            "Строится...",
            YELLOW,
        );
    }
    // Метки: кровать — синий квадрат, смерть — крест.
    let picture = crate::renderer::MAP_SIZE as f32;
    for &(px, py, mark) in map.marks {
        let mx = (x + px / picture * w).floor();
        let my = (y + py / picture * h).floor();
        if mx < x || my < y || mx >= x + w || my >= y + h {
            continue;
        }
        match mark {
            MapMark::Bed => {
                ui.rect(mx - 3.0, my - 3.0, 7.0, 7.0, [0.0, 0.0, 0.0, 1.0]);
                ui.rect(mx - 2.0, my - 2.0, 5.0, 5.0, [0.3, 0.55, 1.0, 1.0]);
            }
            MapMark::Flag => {
                // Древко и красное полотнище, низ древка — точка метки.
                ui.rect(mx - 1.0, my - 8.0, 3.0, 10.0, [0.0, 0.0, 0.0, 1.0]);
                ui.rect(mx, my - 7.0, 1.0, 8.0, [0.9, 0.85, 0.75, 1.0]);
                ui.rect(mx + 1.0, my - 8.0, 6.0, 5.0, [0.0, 0.0, 0.0, 1.0]);
                ui.rect(mx + 1.0, my - 7.0, 5.0, 3.0, [0.9, 0.2, 0.15, 1.0]);
            }
            MapMark::Camp => {
                // Огонёк: оранжевый треугольник в тёмной обводке.
                for row in 0..4 {
                    let r = row as f32;
                    ui.rect(mx - r - 1.0, my - 3.0 + r, 2.0 * r + 3.0, 1.0, [0.0, 0.0, 0.0, 1.0]);
                    ui.rect(mx - r, my - 3.0 + r, 2.0 * r + 1.0, 1.0, [1.0, 0.6, 0.15, 1.0]);
                }
                ui.rect(mx - 4.0, my + 1.0, 9.0, 1.0, [0.0, 0.0, 0.0, 1.0]);
            }
            MapMark::Bedroll => {
                ui.rect(mx - 3.0, my - 2.0, 7.0, 5.0, [0.0, 0.0, 0.0, 1.0]);
                ui.rect(mx - 2.0, my - 1.0, 5.0, 3.0, [0.3, 0.6, 0.25, 1.0]);
            }
            MapMark::Death => {
                for d in -2..=2 {
                    let d = d as f32;
                    ui.rect(mx + d - 1.0, my + d - 1.0, 3.0, 3.0, [0.0, 0.0, 0.0, 1.0]);
                    ui.rect(mx + d - 1.0, my - d - 1.0, 3.0, 3.0, [0.0, 0.0, 0.0, 1.0]);
                }
                for d in -2..=2 {
                    let d = d as f32;
                    ui.rect(mx + d, my + d, 1.0, 1.0, [0.95, 0.85, 0.8, 1.0]);
                    ui.rect(mx + d, my - d, 1.0, 1.0, [0.95, 0.85, 0.8, 1.0]);
                }
            }
        }
    }
    // Подписи флажков — справа от полотнища, на тёмной плашке; набираемая — жёлтая с курсором.
    for label in map.labels {
        let mx = (x + label.px / picture * w).floor();
        let my = (y + label.py / picture * h).floor();
        if mx < x || my < y || mx >= x + w || my >= y + h {
            continue;
        }
        let text = if label.editing {
            format!("{}_", label.text)
        } else {
            label.text.clone()
        };
        if text.is_empty() {
            continue;
        }
        let (tx, ty) = (mx + 9.0, my - 10.0);
        let width = UiBuilder::text_width(&text);
        ui.rect(tx - 2.0, ty - 1.0, width + 4.0, UiBuilder::LINE_HEIGHT + 2.0, [0.0, 0.0, 0.0, 0.6]);
        ui.text(tx, ty, &text, if label.editing { YELLOW } else { WHITE });
    }
    // Игрок — в центре карты.
    let (cx, cy) = ((x + w / 2.0).floor(), (y + h / 2.0).floor());
    ui.rect(cx - 2.0, cy - 2.0, 5.0, 5.0, [0.0, 0.0, 0.0, 1.0]);
    ui.rect(cx - 1.0, cy - 1.0, 3.0, 3.0, [1.0, 0.2, 0.2, 1.0]);
    let hint = if map.creative {
        "Колесо - масштаб  Клик - телепорт  ПКМ - флажок  Enter - подпись  P - PNG  M - закрыть"
    } else {
        "Колесо - масштаб  ПКМ - флажок  Enter - подпись  P - PNG  M - закрыть"
    };
    ui.text(x, y + h + 4.0, hint, GRAY);
    if let Some(hover) = map.hover {
        ui.text(x, y + h + 14.0, hover, WHITE);
    }
}

/// Состояние сетки крафта для отрисовки.
#[derive(Clone, Copy, Debug)]
pub struct CraftingView {
    /// 2 — в инвентаре, 3 — у верстака.
    pub size: usize,
    pub grid: [Option<ItemStack>; 9],
    pub output: Option<ItemStack>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PauseAction {
    Resume,
    ToggleMode,
    Setting(SettingChange),
    /// Настройка погоды (творческий режим).
    Weather(WeatherChange),
    /// Сохранить мир и вернуться в главное меню.
    ToMenu,
    /// Пустить друзей: встроенный сервер начинает принимать подключения по сети.
    OpenToNetwork,
}

/// Погода для меню паузы творческого режима.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherHud {
    pub sky: &'static str,
    /// Сила дождя, проценты.
    pub strength: u32,
    pub locked: bool,
    /// Минуты до смены погоды.
    pub minutes: u32,
    pub precipitation: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, (px, py): (f32, f32)) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

pub fn draw(ui: &mut UiBuilder, view: &HudView) {
    let size = ui.size();
    for ((x, y), name) in &view.name_tags {
        draw_name_tag(ui, (*x, *y), name);
    }

    if view.sleep_fade > 0.0 {
        ui.rect(0.0, 0.0, size.0, size.1, [0.0, 0.0, 0.0, view.sleep_fade]);
    }
    if view.damage_flash > 0.0 {
        ui.rect(0.0, 0.0, size.0, size.1, [0.8, 0.0, 0.0, view.damage_flash]);
    }
    if let Some(lines) = view.debug_lines {
        draw_debug(ui, lines);
    }
    if let Some(vitals) = view.vitals {
        draw_vitals(ui, size, vitals);
        draw_defense(ui, size, view.inventory.defense());
        // Над сытостью — неполные запасы снизу вверх: воздух, вода, тепло.
        let needs = [
            (view.air, [0.55, 0.75, 1.0, 0.9], [0.1, 0.2, 0.5, 0.9]),
            (view.water, [0.2, 0.45, 0.95, 0.9], [0.05, 0.1, 0.35, 0.9]),
            (view.warmth, [0.95, 0.65, 0.3, 0.9], [0.4, 0.2, 0.05, 0.9]),
        ];
        let mut row = 0;
        for (value, fill, edge) in needs {
            if let Some(value) = value {
                draw_need(ui, size, row, value, fill, edge);
                row += 1;
            }
        }
    }
    // На экране карты хотбар не нужен и мешал бы подписям.
    if view.screen != Screen::Map {
        draw_hotbar(ui, size, view);
    }

    if view.screen != Screen::Map {
        draw_chat(ui, size, &view.chat, view.chat_input);
    }

    match view.screen {
        Screen::Playing | Screen::Chat => {}
        Screen::Inventory => draw_inventory(ui, size, view),
        Screen::Paused => draw_pause(ui, size, view),
        Screen::Dead => draw_death(ui, size, view.mouse),
        Screen::Map => {
            if let Some(map) = view.map {
                draw_map(ui, size, map);
            }
        }
    }
}

/// Имя над головой: по центру точки, на тёмной подложке.
fn draw_name_tag(ui: &mut UiBuilder, (x, y): (f32, f32), name: &str) {
    let width = UiBuilder::text_width(name);
    let (left, top) = (
        (x - width / 2.0).floor(),
        (y - UiBuilder::LINE_HEIGHT).floor(),
    );
    ui.rect(
        left - 2.0,
        top - 2.0,
        width + 4.0,
        UiBuilder::LINE_HEIGHT + 3.0,
        [0.0, 0.0, 0.0, 0.4],
    );
    ui.text(left, top, name, WHITE);
}

/// Высота строки чата.
const CHAT_LINE: f32 = UiBuilder::LINE_HEIGHT + 3.0;

/// Чат снизу слева над хотбаром: строки снизу вверх, под ними — поле ввода.
fn draw_chat(ui: &mut UiBuilder, size: (f32, f32), lines: &[(String, f32)], input: Option<&str>) {
    let width = (size.0 * 0.45).clamp(160.0, 360.0);
    let input_y = size.1 - SLOT - 8.0 - CHAT_LINE - 4.0;
    if let Some(input) = input {
        ui.rect(
            2.0,
            input_y - 2.0,
            width,
            CHAT_LINE + 1.0,
            [0.0, 0.0, 0.0, 0.6],
        );
        let text = format!("> {input}");
        // Длинное сообщение прокручивается: виден конец.
        let fits = ((width - 12.0) / 6.0) as usize;
        let count = text.chars().count();
        let shown: String = text.chars().skip(count.saturating_sub(fits)).collect();
        ui.text(5.0, input_y, &shown, WHITE);
        let caret = 5.0 + UiBuilder::text_width(&shown) + 1.0;
        ui.rect(caret, input_y, 1.0, UiBuilder::LINE_HEIGHT, WHITE);
    }
    let mut y = input_y - CHAT_LINE - 2.0;
    for (line, alpha) in lines.iter().rev() {
        if y < size.1 * 0.35 {
            break;
        }
        let shown = fit_text(line, width - 8.0);
        ui.rect(2.0, y - 2.0, width, CHAT_LINE, [0.0, 0.0, 0.0, 0.4 * alpha]);
        ui.text(5.0, y, &shown, [1.0, 1.0, 1.0, *alpha]);
        y -= CHAT_LINE;
    }
}

/// Начало текста, умещающееся в ширину (с многоточием).
fn fit_text(text: &str, width: f32) -> String {
    if UiBuilder::text_width(text) <= width {
        return text.to_string();
    }
    let mut shown = String::new();
    for c in text.chars() {
        if UiBuilder::text_width(&format!("{shown}{c}...")) > width {
            break;
        }
        shown.push(c);
    }
    shown + "..."
}

fn draw_debug(ui: &mut UiBuilder, lines: &[String]) {
    let width = lines
        .iter()
        .map(|line| UiBuilder::text_width(line))
        .fold(0.0, f32::max);
    let line_step = UiBuilder::LINE_HEIGHT + 3.0;
    let height = lines.len() as f32 * line_step - 3.0;
    ui.rect(2.0, 2.0, width + 8.0, height + 8.0, [0.0, 0.0, 0.0, 0.45]);
    for (row, line) in lines.iter().enumerate() {
        ui.text(6.0, 6.0 + row as f32 * line_step, line, WHITE);
    }
}

fn hotbar_slot(size: (f32, f32), index: usize) -> Rect {
    let x0 = ((size.0 - HOTBAR_SLOTS as f32 * SLOT) / 2.0).floor();
    Rect {
        x: x0 + index as f32 * SLOT,
        y: size.1 - SLOT - 4.0,
        w: SLOT,
        h: SLOT,
    }
}

fn draw_hotbar(ui: &mut UiBuilder, size: (f32, f32), view: &HudView) {
    for index in 0..HOTBAR_SLOTS {
        let slot = hotbar_slot(size, index);
        draw_slot(ui, slot, view.inventory.slots[index], !view.creative);
    }
    let selected = hotbar_slot(size, view.inventory.selected);
    ui.frame(
        selected.x - 1.0,
        selected.y - 1.0,
        SLOT + 2.0,
        SLOT + 2.0,
        2.0,
        WHITE,
    );

    let label = view.notice.or_else(|| {
        view.inventory
            .selected_stack()
            .map(|stack| stack.item.def().name)
    });
    if view.selection_label > 0.0
        && let Some(name) = label
    {
        let x = ((size.0 - UiBuilder::text_width(name)) / 2.0).floor();
        let bars = match view.vitals {
            None => 0.0,
            Some(_) if view.inventory.defense() > 0 => 19.0,
            Some(_) => 10.0,
        };
        let y = selected.y - 12.0 - bars;
        ui.text(x, y, name, [1.0, 1.0, 1.0, view.selection_label]);
    }
}

/// Здоровье (красные) и сытость (оранжевые) — по 10 значков, каждый на 2 единицы.
fn draw_vitals(ui: &mut UiBuilder, size: (f32, f32), (health, food): (u8, u8)) {
    let first = hotbar_slot(size, 0);
    let last = hotbar_slot(size, HOTBAR_SLOTS - 1);
    let y = first.y - 9.0;
    for index in 0..10u8 {
        let heart_x = first.x + index as f32 * 8.0;
        let food_x = last.x + last.w - 7.0 - index as f32 * 8.0;
        draw_pip(ui, heart_x, y, health, index, [0.9, 0.15, 0.15, 1.0]);
        draw_pip(ui, food_x, y, food, index, [0.85, 0.55, 0.2, 1.0]);
    }
}

/// Защита брони над сердцами: 10 значков по 2 очка, без брони полосы нет.
fn draw_defense(ui: &mut UiBuilder, size: (f32, f32), defense: u8) {
    if defense == 0 {
        return;
    }
    let first = hotbar_slot(size, 0);
    let y = first.y - 18.0;
    for index in 0..10u8 {
        let x = first.x + index as f32 * 8.0;
        draw_pip(ui, x, y, defense, index, [0.78, 0.8, 0.86, 1.0]);
    }
}

/// Запас над полосой сытости (`row` — ряд снизу): по значку на единицу, пустые — тусклые
/// рамки, чтобы было видно, сколько осталось.
fn draw_need(ui: &mut UiBuilder, size: (f32, f32), row: usize, value: u8, fill: [f32; 4], edge: [f32; 4]) {
    let last = hotbar_slot(size, HOTBAR_SLOTS - 1);
    let y = last.y - 18.0 - row as f32 * 9.0;
    for index in 0..10u8 {
        let x = last.x + last.w - 7.0 - index as f32 * 8.0;
        if index < value {
            ui.rect(x + 1.0, y + 1.0, 5.0, 5.0, fill);
            ui.frame(x, y, 7.0, 7.0, 1.0, edge);
        } else {
            ui.frame(x, y, 7.0, 7.0, 1.0, [edge[0], edge[1], edge[2], 0.35]);
        }
    }
}

fn respawn_button(size: (f32, f32)) -> Rect {
    Rect {
        x: ((size.0 - 140.0) / 2.0).floor(),
        y: (size.1 / 2.0).floor(),
        w: 140.0,
        h: 16.0,
    }
}

/// Нажата ли кнопка «Возродиться» на экране смерти.
pub fn respawn_clicked(size: (f32, f32), point: (f32, f32)) -> bool {
    respawn_button(size).contains(point)
}

fn draw_death(ui: &mut UiBuilder, size: (f32, f32), mouse: Option<(f32, f32)>) {
    ui.rect(0.0, 0.0, size.0, size.1, [0.45, 0.0, 0.0, 0.55]);
    let title = "Вы погибли";
    let x = ((size.0 - UiBuilder::text_width(title)) / 2.0).floor();
    ui.text(x, (size.1 / 2.0 - 24.0).floor(), title, WHITE);

    let button = respawn_button(size);
    let hovered = mouse.is_some_and(|point| button.contains(point));
    ui.rect(
        button.x,
        button.y,
        button.w,
        button.h,
        if hovered { BUTTON_HOVER } else { BUTTON },
    );
    let label = "Возродиться";
    let tx = (button.x + (button.w - UiBuilder::text_width(label)) / 2.0).floor();
    ui.text(
        tx,
        button.y + 4.0,
        label,
        if hovered { YELLOW } else { WHITE },
    );
}

fn draw_pip(ui: &mut UiBuilder, x: f32, y: f32, value: u8, index: u8, color: Color) {
    ui.rect(x, y, 7.0, 7.0, [0.0, 0.0, 0.0, 0.6]);
    let filled = value.saturating_sub(index * 2).min(2);
    if filled > 0 {
        let width = if filled == 2 { 5.0 } else { 2.5 };
        ui.rect(x + 1.0, y + 1.0, width, 5.0, color);
    }
}

fn draw_slot(ui: &mut UiBuilder, slot: Rect, stack: Option<ItemStack>, show_count: bool) {
    ui.rect(slot.x, slot.y, slot.w, slot.h, SLOT_BACKGROUND);
    ui.frame(slot.x, slot.y, slot.w, slot.h, 1.0, SLOT_BORDER);
    if let Some(stack) = stack {
        draw_stack(ui, slot.x + 2.0, slot.y + 2.0, stack, show_count);
    }
}

fn draw_stack(ui: &mut UiBuilder, x: f32, y: f32, stack: ItemStack, show_count: bool) {
    ui.icon(x, y, ICON, stack.item.icon_layer());
    if let Some(left) = stack.durability_left() {
        // Полоска прочности под иконкой: от зелёного к красному.
        let (bar_x, bar_y, width) = (x + 1.0, y + ICON - 2.0, ICON - 2.0);
        ui.rect(bar_x, bar_y, width, 2.0, [0.0, 0.0, 0.0, 1.0]);
        let color = [(1.0 - left) * 1.6, left * 1.2, 0.1, 1.0].map(|c: f32| c.min(1.0));
        ui.rect(bar_x, bar_y, (width * left).max(1.0), 1.0, color);
    }
    if show_count && stack.count > 1 {
        let text = stack.count.to_string();
        let width = UiBuilder::text_width(&text);
        ui.text(x + ICON + 1.0 - width, y + ICON - 6.0, &text, WHITE);
    }
}

/// Окно инвентаря: сверху станция (крафт, сундук, печь), под ней сетка (рюкзак или палитра),
/// внизу хотбар.
struct InventoryLayout {
    panel: Rect,
    grid: (f32, f32),
    top_rows: usize,
    /// Левый верхний угол станции и что это; `None` — палитра творческого режима.
    station: Option<(f32, f32, Station)>,
    /// Левый верхний угол колонки брони (окно инвентаря выживания).
    armor: Option<(f32, f32)>,
}

/// Зазор под станцией.
const CRAFT_GAP: f32 = 8.0;

fn palette_rows() -> usize {
    ItemId::all().count().div_ceil(HOTBAR_SLOTS)
}

/// Высота станции в рядах слотов.
fn station_rows(station: Station) -> usize {
    match station {
        // Окно инвентаря: колонка брони выше сетки 2×2.
        Station::Craft(2) => ARMOR_SLOTS,
        Station::Craft(side) => side,
        Station::Chest | Station::Furnace => 3,
    }
}

fn inventory_layout(size: (f32, f32), station: Option<Station>) -> InventoryLayout {
    let top_rows = match station {
        None => palette_rows(),
        Some(_) => (INVENTORY_SLOTS - HOTBAR_SLOTS) / HOTBAR_SLOTS,
    };
    let station_height = station.map_or(0.0, |station| {
        station_rows(station) as f32 * SLOT + CRAFT_GAP
    });
    let width = HOTBAR_SLOTS as f32 * SLOT + 2.0 * PANEL_PADDING;
    let height = TITLE_HEIGHT
        + station_height
        + (top_rows + 1) as f32 * SLOT
        + HOTBAR_GAP
        + 2.0 * PANEL_PADDING;
    let panel = Rect {
        x: ((size.0 - width) / 2.0).floor(),
        y: ((size.1 - height) / 2.0).floor(),
        w: width,
        h: height,
    };
    let top = panel.y + PANEL_PADDING + TITLE_HEIGHT;
    let left = panel.x + PANEL_PADDING;
    InventoryLayout {
        grid: (left, top + station_height),
        station: station.map(|station| match station {
            // Броня слева, сетка 2×2 — посередине её высоты.
            Station::Craft(2) => (left + 3.0 * SLOT, top + SLOT, station),
            // Сетка крафта сдвинута на слот вправо, чтобы справа уместился результат.
            Station::Craft(_) => (left + SLOT, top, station),
            _ => (left, top, station),
        }),
        armor: (station == Some(Station::Craft(2))).then_some((left, top)),
        panel,
        top_rows,
    }
}

fn slot_at(x: f32, y: f32) -> Rect {
    Rect {
        x,
        y,
        w: SLOT,
        h: SLOT,
    }
}

impl InventoryLayout {
    fn craft_cell(&self, index: usize) -> Option<Rect> {
        let Some((x, y, Station::Craft(side))) = self.station else {
            return None;
        };
        (index < side * side).then(|| {
            slot_at(
                x + (index % side) as f32 * SLOT,
                y + (index / side) as f32 * SLOT,
            )
        })
    }

    /// Слот результата — правее сетки, по её середине.
    fn craft_output(&self) -> Option<Rect> {
        let Some((x, y, Station::Craft(side))) = self.station else {
            return None;
        };
        Some(slot_at(
            x + (side as f32 + 1.5) * SLOT,
            y + ((side - 1) as f32 * SLOT / 2.0).floor(),
        ))
    }

    /// Слот сундука (три ряда по девять) или печи: вход над топливом, результат справа.
    fn container_cell(&self, index: usize) -> Option<Rect> {
        let (x, y, station) = self.station?;
        match station {
            Station::Chest => (index < CHEST_SLOTS).then(|| {
                slot_at(
                    x + (index % HOTBAR_SLOTS) as f32 * SLOT,
                    y + (index / HOTBAR_SLOTS) as f32 * SLOT,
                )
            }),
            Station::Furnace => match index {
                FURNACE_INPUT => Some(slot_at(x + 2.0 * SLOT, y)),
                FURNACE_FUEL => Some(slot_at(x + 2.0 * SLOT, y + 2.0 * SLOT)),
                FURNACE_OUTPUT => Some(slot_at(x + 6.0 * SLOT, y + SLOT)),
                _ => None,
            },
            Station::Craft(_) => None,
        }
    }

    /// Слот брони: колонка сверху вниз — шлем, нагрудник, поножи, ботинки.
    fn armor_cell(&self, index: usize) -> Option<Rect> {
        let (x, y) = self.armor?;
        (index < ARMOR_SLOTS).then(|| slot_at(x, y + index as f32 * SLOT))
    }

    fn container_slots(&self) -> usize {
        match self.station {
            Some((_, _, Station::Chest)) => CHEST_SLOTS,
            Some((_, _, Station::Furnace)) => 3,
            _ => 0,
        }
    }

    /// Клетка сетки; строка `top_rows` — хотбар, отделённый зазором.
    fn cell(&self, row: usize, column: usize) -> Rect {
        let gap = if row >= self.top_rows {
            HOTBAR_GAP
        } else {
            0.0
        };
        Rect {
            x: self.grid.0 + column as f32 * SLOT,
            y: self.grid.1 + row as f32 * SLOT + gap,
            w: SLOT,
            h: SLOT,
        }
    }

    /// Ячейка слота инвентаря (только для режима выживания и хотбара).
    fn slot(&self, index: usize) -> Rect {
        if index < HOTBAR_SLOTS {
            self.cell(self.top_rows, index)
        } else {
            let index = index - HOTBAR_SLOTS;
            self.cell(index / HOTBAR_SLOTS, index % HOTBAR_SLOTS)
        }
    }
}

pub fn inventory_target(
    size: (f32, f32),
    station: Option<Station>,
    point: (f32, f32),
) -> InventoryTarget {
    let layout = inventory_layout(size, station);
    if !layout.panel.contains(point) {
        return InventoryTarget::Outside;
    }
    if layout
        .craft_output()
        .is_some_and(|rect| rect.contains(point))
    {
        return InventoryTarget::CraftOutput;
    }
    for index in 0..9 {
        if layout
            .craft_cell(index)
            .is_some_and(|rect| rect.contains(point))
        {
            return InventoryTarget::CraftGrid(index);
        }
    }
    for index in 0..layout.container_slots() {
        if layout
            .container_cell(index)
            .is_some_and(|rect| rect.contains(point))
        {
            return InventoryTarget::Container(index);
        }
    }
    for index in 0..ARMOR_SLOTS {
        if layout
            .armor_cell(index)
            .is_some_and(|rect| rect.contains(point))
        {
            return InventoryTarget::Armor(index);
        }
    }
    for index in 0..HOTBAR_SLOTS {
        if layout.slot(index).contains(point) {
            return InventoryTarget::Slot(index);
        }
    }
    if station.is_none() {
        for (index, item) in ItemId::all().enumerate() {
            if layout
                .cell(index / HOTBAR_SLOTS, index % HOTBAR_SLOTS)
                .contains(point)
            {
                return InventoryTarget::Palette(item);
            }
        }
    } else {
        for index in HOTBAR_SLOTS..INVENTORY_SLOTS {
            if layout.slot(index).contains(point) {
                return InventoryTarget::Slot(index);
            }
        }
    }
    InventoryTarget::Panel
}

fn draw_inventory(ui: &mut UiBuilder, size: (f32, f32), view: &HudView) {
    ui.rect(0.0, 0.0, size.0, size.1, DIM);
    let station = view.station.map(|station| station.station());
    let layout = inventory_layout(size, station);
    let panel = layout.panel;
    ui.rect(panel.x, panel.y, panel.w, panel.h, PANEL);
    ui.frame(panel.x, panel.y, panel.w, panel.h, 1.0, GRAY);
    let title = match station {
        None => "Предметы",
        Some(Station::Craft(3)) => "Верстак",
        Some(Station::Craft(_)) => "Инвентарь",
        Some(Station::Chest) => match view.station {
            Some(StationView::Chest(_, title)) => title,
            _ => "Сундук",
        },
        Some(Station::Furnace) => "Печь",
    };
    ui.text(layout.grid.0, panel.y + PANEL_PADDING, title, GRAY);

    let palette = station.is_none();
    if palette {
        for (index, item) in ItemId::all().enumerate() {
            let cell = layout.cell(index / HOTBAR_SLOTS, index % HOTBAR_SLOTS);
            draw_slot(ui, cell, Some(ItemStack::new(item, 1)), false);
        }
    } else {
        for index in HOTBAR_SLOTS..INVENTORY_SLOTS {
            draw_slot(ui, layout.slot(index), view.inventory.slots[index], true);
        }
    }
    for index in 0..HOTBAR_SLOTS {
        draw_slot(
            ui,
            layout.slot(index),
            view.inventory.slots[index],
            !view.creative,
        );
    }
    for (index, stack) in view.inventory.armor.iter().enumerate() {
        if let Some(cell) = layout.armor_cell(index) {
            draw_slot(ui, cell, *stack, false);
        }
    }
    match view.station {
        Some(StationView::Crafting(crafting)) => {
            for index in 0..crafting.size * crafting.size {
                if let Some(cell) = layout.craft_cell(index) {
                    draw_slot(ui, cell, crafting.grid[index], true);
                }
            }
            if let Some(output) = layout.craft_output() {
                draw_arrow(ui, output.x - SLOT + 3.0, output.y + SLOT / 2.0 - 1.0, 10.0);
                draw_slot(ui, output, crafting.output, true);
            }
        }
        Some(StationView::Chest(slots, _)) => {
            for (index, stack) in slots.iter().enumerate() {
                if let Some(cell) = layout.container_cell(index) {
                    draw_slot(ui, cell, *stack, true);
                }
            }
        }
        Some(StationView::Furnace {
            slots,
            burn,
            progress,
        }) => {
            if let (Some(input), Some(output)) = (
                layout.container_cell(FURNACE_INPUT),
                layout.container_cell(FURNACE_OUTPUT),
            ) {
                // Огонь между входом и топливом убывает по мере сгорания.
                let (fx, fy) = (input.x + 6.0, input.y + SLOT + 4.0);
                ui.rect(fx, fy, 8.0, 12.0, SLOT_BACKGROUND);
                let flame = (12.0 * burn).round();
                ui.rect(fx, fy + 12.0 - flame, 8.0, flame, FLAME);
                // Стрелка к результату заполняется по готовности предмета.
                let (ax, ay) = (input.x + 1.5 * SLOT, output.y + SLOT / 2.0 - 1.0);
                draw_arrow(ui, ax, ay, 2.0 * SLOT);
                ui.rect(ax, ay, (progress * 2.0 * SLOT).round(), 3.0, WHITE);
            }
            for (index, stack) in slots.iter().enumerate() {
                if let Some(cell) = layout.container_cell(index) {
                    draw_slot(ui, cell, *stack, true);
                }
            }
        }
        None => {}
    }

    let Some(mouse) = view.mouse else {
        return;
    };
    let target = inventory_target(size, station, mouse);
    let hovered = match target {
        InventoryTarget::Slot(index) => Some((layout.slot(index), view.inventory.slots[index])),
        InventoryTarget::CraftGrid(index) => match view.station {
            Some(StationView::Crafting(crafting)) => layout
                .craft_cell(index)
                .map(|cell| (cell, crafting.grid[index])),
            _ => None,
        },
        InventoryTarget::CraftOutput => match view.station {
            Some(StationView::Crafting(crafting)) => {
                layout.craft_output().map(|cell| (cell, crafting.output))
            }
            _ => None,
        },
        InventoryTarget::Container(index) => {
            let stack = match view.station {
                Some(StationView::Chest(slots, _)) => slots.get(index).copied().flatten(),
                Some(StationView::Furnace { slots, .. }) => slots.get(index).copied().flatten(),
                _ => None,
            };
            layout.container_cell(index).map(|cell| (cell, stack))
        }
        InventoryTarget::Armor(index) => layout
            .armor_cell(index)
            .map(|cell| (cell, view.inventory.armor[index])),
        InventoryTarget::Palette(item) => {
            let index = item.0 as usize;
            Some((
                layout.cell(index / HOTBAR_SLOTS, index % HOTBAR_SLOTS),
                Some(ItemStack::new(item, 1)),
            ))
        }
        _ => None,
    };
    if let Some((cell, stack)) = hovered {
        ui.rect(
            cell.x + 1.0,
            cell.y + 1.0,
            cell.w - 2.0,
            cell.h - 2.0,
            HOVER,
        );
        match (stack, view.cursor_stack, target) {
            (Some(stack), None, _) => {
                let def = stack.item.def();
                let text = match def.defense() {
                    0 => def.name.to_string(),
                    defense => format!("{}, защита {defense}", def.name),
                };
                draw_tooltip(ui, mouse, &text);
            }
            // Пустой слот брони подсказывает, что в него надевается.
            (None, None, InventoryTarget::Armor(index)) => {
                draw_tooltip(ui, mouse, ArmorSlot::ALL[index].name());
            }
            _ => {}
        }
    }
    if let Some(stack) = view.cursor_stack {
        draw_stack(
            ui,
            mouse.0 - ICON / 2.0,
            mouse.1 - ICON / 2.0,
            stack,
            !view.creative,
        );
    }
}

/// Стрелка вправо длиной `length`.
fn draw_arrow(ui: &mut UiBuilder, x: f32, y: f32, length: f32) {
    ui.rect(x, y, length, 3.0, GRAY);
    ui.rect(x + length - 2.0, y - 2.0, 2.0, 7.0, GRAY);
    ui.rect(x + length, y - 1.0, 2.0, 5.0, GRAY);
}

fn draw_tooltip(ui: &mut UiBuilder, (x, y): (f32, f32), text: &str) {
    let width = UiBuilder::text_width(text) + 6.0;
    let (x, y) = (x + 8.0, y - 12.0);
    ui.rect(
        x,
        y,
        width,
        UiBuilder::LINE_HEIGHT + 6.0,
        [0.05, 0.0, 0.1, 0.95],
    );
    ui.text(x + 3.0, y + 3.0, text, WHITE);
}

/// Строка колонки кнопок: подпись, пара кнопок «−»/«+» или действие всей строки.
pub type ButtonRow<A> = (String, Option<(A, A)>, Option<A>);

pub struct Button<A> {
    pub rect: Rect,
    pub action: Option<A>,
    pub label: String,
    /// Недоступная кнопка видна, но не нажимается.
    pub enabled: bool,
}

impl<A> Button<A> {
    pub fn new(rect: Rect, label: impl Into<String>, action: A) -> Self {
        Self {
            rect,
            action: Some(action),
            label: label.into(),
            enabled: true,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

pub const BUTTON_HEIGHT: f32 = 16.0;
pub const BUTTON_GAP: f32 = 4.0;

/// Высота колонки из `rows` строк.
pub fn column_height(rows: usize) -> f32 {
    rows as f32 * (BUTTON_HEIGHT + BUTTON_GAP) - BUTTON_GAP
}

/// Колонка кнопок шириной `width` с левым верхним углом в (`x`, `top`).
pub fn button_column<A: Copy>(
    rows: Vec<ButtonRow<A>>,
    x: f32,
    top: f32,
    width: f32,
) -> Vec<Button<A>> {
    const SMALL: f32 = 16.0;
    let mut y = top;
    let mut buttons = Vec::new();
    for (label, adjust, action) in rows {
        let row = |x, w| Rect {
            x,
            y,
            w,
            h: BUTTON_HEIGHT,
        };
        match adjust {
            // Значение и кнопки «−» / «+» справа.
            Some((minus, plus)) => {
                let label_width = width - 2.0 * (SMALL + BUTTON_GAP);
                buttons.push(Button {
                    rect: row(x, label_width),
                    action: None,
                    label,
                    enabled: true,
                });
                for (offset, action, text) in [(0.0, minus, "-"), (1.0, plus, "+")] {
                    let left = x + label_width + BUTTON_GAP + offset * (SMALL + BUTTON_GAP);
                    buttons.push(Button::new(row(left, SMALL), text, action));
                }
            }
            None => buttons.push(Button {
                rect: row(x, width),
                action,
                label,
                enabled: true,
            }),
        }
        y += BUTTON_HEIGHT + BUTTON_GAP;
    }
    buttons
}

/// Строки настроек — общие для паузы и главного меню.
pub fn settings_rows<A>(
    settings: &Settings,
    wrap: impl Fn(SettingChange) -> A,
) -> Vec<ButtonRow<A>> {
    vec![
        (
            format!("Дальность: {}", settings.view_distance),
            Some((
                wrap(SettingChange::ViewDistance(-2)),
                wrap(SettingChange::ViewDistance(2)),
            )),
            None,
        ),
        (
            format!("Обзор: {}°", settings.fov),
            Some((wrap(SettingChange::Fov(-5)), wrap(SettingChange::Fov(5)))),
            None,
        ),
        (
            format!("Мышь: {:.2}", settings.sensitivity),
            Some((
                wrap(SettingChange::Sensitivity(-1)),
                wrap(SettingChange::Sensitivity(1)),
            )),
            None,
        ),
        (
            format!("Vsync: {}", if settings.vsync { "вкл" } else { "выкл" }),
            None,
            Some(wrap(SettingChange::ToggleVsync)),
        ),
        (
            format!("Затенение: {}", if settings.ssao { "вкл" } else { "выкл" }),
            None,
            Some(wrap(SettingChange::ToggleSsao)),
        ),
        (
            format!(
                "Тени: {}",
                ["выкл", "низкие", "средние", "высокие"][settings.shadows.clamp(0, 3) as usize]
            ),
            Some((
                wrap(SettingChange::Shadows(-1)),
                wrap(SettingChange::Shadows(1)),
            )),
            None,
        ),
        (
            format!(
                "Облака: {}",
                if settings.volumetric_clouds {
                    "объёмные"
                } else {
                    "простые"
                }
            ),
            None,
            Some(wrap(SettingChange::ToggleClouds)),
        ),
        (
            format!(
                "Цветокоррекция: {}",
                if settings.color_grading {
                    "вкл"
                } else {
                    "выкл"
                }
            ),
            None,
            Some(wrap(SettingChange::ToggleGrading)),
        ),
        (
            format!(
                "Сглаживание: {}",
                if settings.antialiasing {
                    "вкл"
                } else {
                    "выкл"
                }
            ),
            None,
            Some(wrap(SettingChange::ToggleAntialiasing)),
        ),
        (
            format!(
                "Эффекты: {}",
                ["минимум", "средние", "полные"][settings.effects.clamp(0, 2) as usize]
            ),
            Some((
                wrap(SettingChange::Effects(-1)),
                wrap(SettingChange::Effects(1)),
            )),
            None,
        ),
        (
            if settings.auto_render_scale {
                "Разрешение 3D: авто".into()
            } else {
                format!("Разрешение 3D: {}%", settings.render_scale)
            },
            Some((
                wrap(SettingChange::RenderScale(-1)),
                wrap(SettingChange::RenderScale(1)),
            )),
            None,
        ),
        (
            match settings.lod_horizon {
                0 => "Горизонт: выкл".into(),
                km => format!("Горизонт: {km} км"),
            },
            Some((
                wrap(SettingChange::LodHorizon(-1)),
                wrap(SettingChange::LodHorizon(1)),
            )),
            None,
        ),
        (
            format!(
                "Детали вдали: {}",
                ["низкие", "средние", "высокие"][(settings.lod_detail - 1) as usize]
            ),
            Some((
                wrap(SettingChange::LodDetail(-1)),
                wrap(SettingChange::LodDetail(1)),
            )),
            None,
        ),
        (
            match settings.lod_blend {
                0 => "Переход: резкий".into(),
                1 => "Переход: 1 чанк".into(),
                chunks => format!("Переход: {chunks} чанка"),
            },
            Some((
                wrap(SettingChange::LodBlend(-1)),
                wrap(SettingChange::LodBlend(1)),
            )),
            None,
        ),
    ]
}

/// Действие доступной кнопки под точкой.
pub fn button_at<A: Copy>(buttons: &[Button<A>], point: (f32, f32)) -> Option<A> {
    buttons
        .iter()
        .find(|button| button.enabled && button.rect.contains(point))
        .and_then(|button| button.action)
}

pub fn draw_buttons<A>(ui: &mut UiBuilder, buttons: &[Button<A>], mouse: Option<(f32, f32)>) {
    for button in buttons {
        let rect = button.rect;
        let hovered = button.enabled && mouse.is_some_and(|mouse| rect.contains(mouse));
        let (background, text) = match (button.action.is_some(), button.enabled, hovered) {
            (false, _, _) => ([0.0, 0.0, 0.0, 0.0], GRAY),
            (true, false, _) => (BUTTON_DISABLED, DISABLED_TEXT),
            (true, true, true) => (BUTTON_HOVER, YELLOW),
            (true, true, false) => (BUTTON, WHITE),
        };
        ui.rect(rect.x, rect.y, rect.w, rect.h, background);
        let width = UiBuilder::text_width(&button.label);
        let tx = (rect.x + (rect.w - width) / 2.0).floor();
        let ty = (rect.y + (rect.h - UiBuilder::LINE_HEIGHT) / 2.0).floor();
        ui.text(tx, ty, &button.label, text);
    }
}

/// Строка текста по центру экрана по горизонтали.
pub fn draw_centered(ui: &mut UiBuilder, y: f32, text: &str, color: Color) {
    let x = ((ui.size().0 - UiBuilder::text_width(text)) / 2.0).floor();
    ui.text(x, y.floor(), text, color);
}

/// Ширина колонки кнопок паузы.
const PAUSE_COLUMN_WIDTH: f32 = 180.0;

/// Кнопки паузы: основная колонка, а в творческом режиме справа от неё — колонка погоды.
fn pause_buttons(
    size: (f32, f32),
    settings: &Settings,
    creative: bool,
    weather: Option<&WeatherHud>,
    network: Option<&str>,
) -> Vec<Button<PauseAction>> {
    const WIDTH: f32 = PAUSE_COLUMN_WIDTH;
    const COLUMN_GAP: f32 = 16.0;
    let mode = if creative {
        "творческий"
    } else {
        "выживание"
    };
    let mut rows: Vec<ButtonRow<PauseAction>> = vec![
        ("Продолжить".into(), None, Some(PauseAction::Resume)),
        (
            format!("Режим: {mode}"),
            None,
            Some(PauseAction::ToggleMode),
        ),
    ];
    rows.extend(settings_rows(settings, PauseAction::Setting));
    match network {
        None => {}
        Some("") => rows.push((
            "Открыть для сети".into(),
            None,
            Some(PauseAction::OpenToNetwork),
        )),
        Some(address) => rows.push((format!("Сервер: {address}"), None, None)),
    }
    rows.push((
        "Сохранить и выйти в меню".into(),
        None,
        Some(PauseAction::ToMenu),
    ));

    let total = column_height(rows.len());
    let top = ((size.1 - total) / 2.0).floor() + 10.0;
    let Some(weather) = weather else {
        let x = ((size.0 - WIDTH) / 2.0).floor();
        return button_column(rows, x, top, WIDTH);
    };
    let left = ((size.0 - 2.0 * WIDTH - COLUMN_GAP) / 2.0).floor();
    let mut buttons = button_column(rows, left, top, WIDTH);
    buttons.extend(button_column(
        weather_rows(weather),
        left + WIDTH + COLUMN_GAP,
        top,
        WIDTH,
    ));
    buttons
}

/// Строки колонки погоды.
fn weather_rows(weather: &WeatherHud) -> Vec<ButtonRow<PauseAction>> {
    let change = PauseAction::Weather;
    let adjust = |make: fn(i32) -> WeatherChange| Some((change(make(-1)), change(make(1))));
    vec![
        (
            format!("Погода: {}", weather.sky),
            adjust(WeatherChange::Sky),
            None,
        ),
        (
            format!("Сила дождя: {}%", weather.strength),
            adjust(WeatherChange::Strength),
            None,
        ),
        (
            format!("Осадки: {}", weather.precipitation),
            adjust(WeatherChange::Precipitation),
            None,
        ),
        (
            format!(
                "Смена погоды: {}",
                if weather.locked { "выкл" } else { "вкл" }
            ),
            None,
            Some(change(WeatherChange::ToggleLock)),
        ),
        (
            if weather.locked {
                "До смены: никогда".into()
            } else {
                format!("До смены: {} мин", weather.minutes)
            },
            adjust(WeatherChange::Duration),
            None,
        ),
        (
            "Ударить молнией".into(),
            None,
            Some(change(WeatherChange::Strike)),
        ),
    ]
}

pub fn pause_action(
    size: (f32, f32),
    settings: &Settings,
    creative: bool,
    weather: Option<&WeatherHud>,
    network: Option<&str>,
    point: (f32, f32),
) -> Option<PauseAction> {
    button_at(
        &pause_buttons(size, settings, creative, weather, network),
        point,
    )
}

fn draw_pause(ui: &mut UiBuilder, size: (f32, f32), view: &HudView) {
    ui.rect(0.0, 0.0, size.0, size.1, DIM);
    let buttons = pause_buttons(
        size,
        view.settings,
        view.creative,
        view.weather.as_ref(),
        view.network.as_deref(),
    );
    // «Пауза» — по центру основной колонки (её первая кнопка — «Продолжить»).
    if let Some(first) = buttons.first() {
        let x = (first.rect.x + (first.rect.w - UiBuilder::text_width("Пауза")) / 2.0).floor();
        ui.text(x, first.rect.y - 16.0, "Пауза", WHITE);
    }
    // Заголовок колонки погоды — над её первой строкой, по центру колонки.
    if view.weather.is_some()
        && let Some(first) = buttons
            .iter()
            .find(|button| button.label.starts_with("Погода:"))
    {
        let title = "Погода (творческий)";
        let x = (first.rect.x + (PAUSE_COLUMN_WIDTH - UiBuilder::text_width(title)) / 2.0).floor();
        ui.text(x, first.rect.y - 16.0, title, WHITE);
    }
    draw_buttons(ui, &buttons, view.mouse);
}

/// Пример интерфейса для PNG-превью в тестах рендерера.
#[cfg(test)]
pub fn draw_preview(ui: &mut UiBuilder, variant: usize) {
    use crate::items::{ToolKind, ToolTier};

    let mut inventory = Inventory::default();
    inventory.add(ItemId::COBBLESTONE, 64);
    inventory.add(ItemId::PLANKS, 23);
    inventory.add(ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron), 1);
    inventory.add(ItemId::TALL_GRASS, 5);
    inventory.add(ItemId::APPLE, 3);
    inventory.slots[12] = Some(ItemStack::new(ItemId::DIAMOND, 7));
    inventory.slots[20] = Some(ItemStack::new(ItemId::OAK_LEAVES, 40));
    inventory.selected = 2;

    let settings = Settings::default();
    let debug = [
        "Voxel Engine".to_string(),
        "60 FPS  кадр 16.67 мс (макс. 21.60)".to_string(),
        "XYZ -12.5 64.0 3.2  ходьба".to_string(),
    ];
    let size = ui.size();
    let (screen, creative, mouse) = match variant {
        0 => (Screen::Inventory, false, {
            let slot = inventory_layout(size, Some(Station::Craft(2))).slot(12);
            (slot.x + 10.0, slot.y + 10.0)
        }),
        1 => (Screen::Inventory, true, (size.0 / 2.0, size.1 / 2.0)),
        4 => (Screen::Inventory, false, (0.0, 0.0)),
        5 => (Screen::Map, true, (0.0, 0.0)),
        2 => (Screen::Paused, false, (size.0 / 2.0, size.1 / 2.0 - 2.0)),
        6 => (
            Screen::Paused,
            true,
            (size.0 / 2.0 + 60.0, size.1 / 2.0 - 70.0),
        ),
        _ => (Screen::Playing, false, (0.0, 0.0)),
    };
    let labels = [
        MapLabel {
            px: 330.0,
            py: 260.0,
            text: "Шахта у озера".into(),
            editing: false,
        },
        MapLabel {
            px: 360.0,
            py: 300.0,
            text: "Дом".into(),
            editing: true,
        },
    ];
    let view = HudView {
        screen,
        creative,
        inventory: &inventory,
        cursor_stack: None,
        mouse: Some(mouse),
        debug_lines: Some(&debug),
        settings: &settings,
        selection_label: 1.0,
        notice: None,
        map: (variant == 5).then_some(MapHud {
            creative: true,
            marks: &[
                (300.0, 200.0, MapMark::Bed),
                (200.0, 300.0, MapMark::Death),
                (330.0, 260.0, MapMark::Flag),
                (240.0, 220.0, MapMark::Camp),
                (280.0, 300.0, MapMark::Bedroll),
            ],
            labels: &labels,
            scale: 4,
            building: false,
            hover: Some("120 -64  биом Forest высота 70.5  конт. 0.31  темп. 0.10  влаж. 0.22"),
        }),
        vitals: (!creative).then_some((17, 12)),
        air: (variant == 3).then_some(6),
        warmth: (variant == 3).then_some(3),
        water: (variant == 3).then_some(7),
        damage_flash: 0.0,
        sleep_fade: 0.0,
        weather: (variant == 6).then_some(WeatherHud {
            sky: "гроза",
            strength: 80,
            locked: false,
            minutes: 7,
            precipitation: "по биому",
        }),
        station: match (creative, variant) {
            (true, _) => None,
            (false, 4) => Some(StationView::Furnace {
                slots: [
                    Some(ItemStack::new(ItemId::IRON_ORE, 5)),
                    Some(ItemStack::new(ItemId::COAL, 2)),
                    Some(ItemStack::new(ItemId::IRON_INGOT, 3)),
                ],
                burn: 0.6,
                progress: 0.4,
            }),
            (false, _) => Some(StationView::Crafting({
                let mut grid = [None; 9];
                grid[0] = Some(ItemStack::new(ItemId::OAK_LOG, 3));
                CraftingView {
                    size: 2,
                    grid,
                    output: Some(ItemStack::new(ItemId::PLANKS, 4)),
                }
            })),
        },
        network: None,
        chat: vec![("<Друг> привет!".into(), 1.0)],
        chat_input: None,
        name_tags: Vec::new(),
    };
    draw(ui, &view);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (640.0, 400.0);

    fn center(rect: Rect) -> (f32, f32) {
        (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
    }

    #[test]
    fn every_inventory_slot_is_hit_at_its_center() {
        let layout = inventory_layout(SIZE, Some(Station::Craft(2)));
        for index in 0..INVENTORY_SLOTS {
            assert_eq!(
                inventory_target(SIZE, Some(Station::Craft(2)), center(layout.slot(index))),
                InventoryTarget::Slot(index)
            );
        }
        assert_eq!(
            inventory_target(SIZE, Some(Station::Craft(2)), (1.0, 1.0)),
            InventoryTarget::Outside
        );
    }

    #[test]
    fn crafting_cells_and_output_are_hit() {
        for side in [2, 3] {
            let layout = inventory_layout(SIZE, Some(Station::Craft(side)));
            for index in 0..side * side {
                let cell = layout.craft_cell(index).unwrap();
                assert_eq!(
                    inventory_target(SIZE, Some(Station::Craft(side)), center(cell)),
                    InventoryTarget::CraftGrid(index)
                );
            }
            let output = layout.craft_output().unwrap();
            assert_eq!(
                inventory_target(SIZE, Some(Station::Craft(side)), center(output)),
                InventoryTarget::CraftOutput
            );
            // Рюкзак остаётся кликабельным под сеткой.
            assert_eq!(
                inventory_target(SIZE, Some(Station::Craft(side)), center(layout.slot(20))),
                InventoryTarget::Slot(20)
            );
        }
    }

    #[test]
    fn creative_palette_cells_map_to_items() {
        let layout = inventory_layout(SIZE, None);
        let cell = layout.cell(1, 2);
        assert_eq!(
            inventory_target(SIZE, None, center(cell)),
            InventoryTarget::Palette(ItemId(11))
        );
        assert_eq!(
            inventory_target(SIZE, None, center(layout.slot(4))),
            InventoryTarget::Slot(4)
        );
    }

    #[test]
    fn container_slots_are_hit() {
        for (station, count) in [(Station::Chest, CHEST_SLOTS), (Station::Furnace, 3)] {
            let layout = inventory_layout(SIZE, Some(station));
            for index in 0..count {
                let cell = layout.container_cell(index).unwrap();
                assert_eq!(
                    inventory_target(SIZE, Some(station), center(cell)),
                    InventoryTarget::Container(index)
                );
            }
            assert_eq!(
                inventory_target(SIZE, Some(station), center(layout.slot(30))),
                InventoryTarget::Slot(30)
            );
        }
    }

    #[test]
    fn armor_slots_are_hit_only_in_survival_inventory() {
        let station = Some(Station::Craft(2));
        let layout = inventory_layout(SIZE, station);
        for index in 0..ARMOR_SLOTS {
            let cell = layout.armor_cell(index).unwrap();
            assert_eq!(
                inventory_target(SIZE, station, center(cell)),
                InventoryTarget::Armor(index)
            );
        }
        for index in 0..4 {
            let cell = layout.craft_cell(index).unwrap();
            assert_eq!(
                inventory_target(SIZE, station, center(cell)),
                InventoryTarget::CraftGrid(index)
            );
        }
        assert_eq!(
            inventory_target(SIZE, station, center(layout.craft_output().unwrap())),
            InventoryTarget::CraftOutput
        );
        assert!(inventory_layout(SIZE, Some(Station::Craft(3))).armor_cell(0).is_none());
    }

    #[test]
    fn pause_buttons_are_clickable() {
        let settings = Settings::default();
        let weather = WeatherHud {
            sky: "гроза",
            strength: 80,
            locked: false,
            minutes: 7,
            precipitation: "по биому",
        };
        for (creative, weather, network) in [
            (false, None, Some("")),
            (true, Some(&weather), Some("192.168.1.5:24680")),
            (false, None, None),
        ] {
            let buttons = pause_buttons(SIZE, &settings, creative, weather, network);
            for button in &buttons {
                assert!(button.rect.x >= 0.0 && button.rect.x + button.rect.w <= SIZE.0);
                assert!(button.rect.y >= 0.0 && button.rect.y + button.rect.h <= SIZE.1);
                assert_eq!(
                    pause_action(
                        SIZE,
                        &settings,
                        creative,
                        weather,
                        network,
                        center(button.rect)
                    ),
                    button.action
                );
            }
            assert_eq!(
                buttons
                    .iter()
                    .any(|button| button.action == Some(PauseAction::OpenToNetwork)),
                network == Some("")
            );
            assert!(
                buttons
                    .iter()
                    .any(|button| button.action == Some(PauseAction::ToMenu))
            );
            let weather_buttons = buttons
                .iter()
                .filter(|button| matches!(button.action, Some(PauseAction::Weather(_))))
                .count();
            // Шесть строк: четыре с «−»/«+» и две кнопки.
            assert_eq!(weather_buttons, if creative { 10 } else { 0 });
        }
    }
}
