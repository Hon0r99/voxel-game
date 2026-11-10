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
pub const YELLOW: Color = [1.0, 0.9, 0.4, 1.0];
/// Затемнение мира под окнами — тёплое, как сумерки.
pub const DIM: Color = [0.08, 0.05, 0.02, 0.5];
const FLAME: Color = [0.95, 0.5, 0.12, 1.0];

// Стиль «старая бумага»: листы пергамента, чернила, утопленные слоты.
pub const PAPER: Color = [0.87, 0.79, 0.63, 1.0];
pub const PAPER_LIGHT: Color = [0.95, 0.9, 0.77, 1.0];
pub const PAPER_SHADE: Color = [0.73, 0.63, 0.46, 1.0];
/// Основной текст и контуры.
pub const INK: Color = [0.22, 0.14, 0.08, 1.0];
/// Второстепенный текст: подписи, подсказки.
pub const INK_FADED: Color = [0.45, 0.35, 0.23, 1.0];
/// Выделение: наведённая кнопка, выбранный мир, ошибки.
pub const INK_RED: Color = [0.62, 0.14, 0.08, 1.0];
const SLOT_FILL: Color = [0.68, 0.58, 0.42, 1.0];
const SLOT_DARK: Color = [0.42, 0.33, 0.21, 1.0];
const SLOT_LIGHT: Color = [0.94, 0.88, 0.73, 1.0];
const HOVER: Color = [1.0, 0.97, 0.85, 0.35];
const BUTTON: Color = [0.9, 0.83, 0.68, 1.0];
const BUTTON_HOVER: Color = [0.97, 0.93, 0.8, 1.0];
const BUTTON_DISABLED: Color = [0.76, 0.67, 0.5, 1.0];

/// Простой хеш для пятен бумаги: одинаков в каждом кадре.
fn speck_hash(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^ (h >> 12)
}

fn with_alpha([r, g, b, a]: Color, alpha: f32) -> Color {
    [r, g, b, a * alpha]
}

/// Контур в пиксель со срезанными углами — пиксельная «скруглённость».
fn notched_outline(ui: &mut UiBuilder, rect: Rect, color: Color) {
    let Rect { x, y, w, h } = rect;
    ui.rect(x + 1.0, y, w - 2.0, 1.0, color);
    ui.rect(x + 1.0, y + h - 1.0, w - 2.0, 1.0, color);
    ui.rect(x, y + 1.0, 1.0, h - 2.0, color);
    ui.rect(x + w - 1.0, y + 1.0, 1.0, h - 2.0, color);
}

/// Лист старой бумаги: тень под листом, контур чернилами, блик сверху-слева, тень
/// снизу-справа, потемневшие края и пятнышки. `alpha` — непрозрачность всего листа.
pub fn draw_paper(ui: &mut UiBuilder, rect: Rect, alpha: f32) {
    let Rect { x, y, w, h } = rect;
    let a = |color| with_alpha(color, alpha);
    ui.rect(x + 2.0, y + h, w - 1.0, 2.0, [0.0, 0.0, 0.0, 0.3 * alpha]);
    ui.rect(x + w, y + 2.0, 2.0, h - 2.0, [0.0, 0.0, 0.0, 0.3 * alpha]);
    notched_outline(ui, rect, a(INK));
    ui.rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, a(PAPER));
    // Края листа пожелтели сильнее середины.
    let edge = a([PAPER_SHADE[0], PAPER_SHADE[1], PAPER_SHADE[2], 0.35]);
    ui.frame(x + 2.0, y + 2.0, w - 4.0, h - 4.0, 2.0, edge);
    ui.rect(x + 1.0, y + 1.0, w - 2.0, 1.0, a(PAPER_LIGHT));
    ui.rect(x + 1.0, y + 2.0, 1.0, h - 3.0, a(PAPER_LIGHT));
    ui.rect(x + 2.0, y + h - 2.0, w - 3.0, 1.0, a(PAPER_SHADE));
    ui.rect(x + w - 2.0, y + 2.0, 1.0, h - 4.0, a(PAPER_SHADE));
    // Пятнышки и волокна по сетке 5×5 — от положения на листе, не на экране.
    let (cols, rows) = (((w - 8.0) / 5.0) as u32, ((h - 8.0) / 5.0) as u32);
    for row in 0..rows {
        for col in 0..cols {
            let hash = speck_hash(col, row);
            let (px, py) = (
                x + 4.0 + (col * 5 + hash % 4) as f32,
                y + 4.0 + (row * 5 + (hash >> 4) % 4) as f32,
            );
            match hash >> 8 & 31 {
                0..=3 => ui.rect(px, py, 1.0, 1.0, a([0.6, 0.5, 0.34, 0.45])),
                4 => ui.rect(px, py, 2.0, 1.0, a([0.98, 0.95, 0.85, 0.5])),
                5 => ui.rect(px, py, 1.0, 1.0, a([0.5, 0.38, 0.24, 0.35])),
                _ => {}
            }
        }
    }
}

/// Утопленная ячейка: тёмная кромка сверху-слева, светлая снизу-справа.
fn draw_inset(ui: &mut UiBuilder, rect: Rect, fill: Color) {
    let Rect { x, y, w, h } = rect;
    ui.rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, fill);
    ui.rect(x, y, w, 1.0, SLOT_DARK);
    ui.rect(x, y + 1.0, 1.0, h - 1.0, SLOT_DARK);
    ui.rect(x + 1.0, y + h - 1.0, w - 1.0, 1.0, SLOT_LIGHT);
    ui.rect(x + w - 1.0, y + 1.0, 1.0, h - 2.0, SLOT_LIGHT);
}

/// Прямоугольник, охватывающий все `rects`.
pub fn union(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect {
            x,
            y,
            w: (a.x + a.w).max(b.x + b.w) - x,
            h: (a.y + a.h).max(b.y + b.h) - y,
        }
    })
}

/// Поля листа вокруг содержимого.
pub const SHEET_PADDING: f32 = 10.0;
/// Место под заголовок листа над содержимым.
pub const SHEET_TITLE: f32 = 18.0;

/// Лист бумаги вокруг `content` с заголовком сверху по центру.
pub fn draw_sheet(ui: &mut UiBuilder, content: Rect, title: Option<&str>) {
    let top = if title.is_some() { SHEET_TITLE } else { 0.0 };
    let sheet = Rect {
        x: content.x - SHEET_PADDING,
        y: content.y - SHEET_PADDING - top,
        w: content.w + 2.0 * SHEET_PADDING,
        h: content.h + 2.0 * SHEET_PADDING + top,
    };
    draw_paper(ui, sheet, 1.0);
    if let Some(title) = title {
        let width = UiBuilder::text_width(title);
        let tx = (sheet.x + (sheet.w - width) / 2.0).floor();
        let ty = sheet.y + SHEET_PADDING - 2.0;
        ui.text(tx, ty, title, INK);
        // Росчерк под заголовком.
        ui.rect(tx - 4.0, ty + UiBuilder::LINE_HEIGHT + 3.0, width + 8.0, 1.0, INK_FADED);
    }
}

/// Пиксельный значок по маске: `o` — контур, `f` — заливка, `h` — блик, `b` — кость/белое;
/// `fill(column)` — цвет заливки в столбце (половинки сердец), `None` — пустая.
fn draw_mask(
    ui: &mut UiBuilder,
    (x, y): (f32, f32),
    rows: &[&str],
    fill: impl Fn(usize) -> Option<Color>,
) {
    const EMPTY: Color = [0.18, 0.12, 0.08, 0.55];
    for (row, line) in rows.iter().enumerate() {
        for (column, c) in line.chars().enumerate() {
            let color = match c {
                'o' => [0.12, 0.07, 0.04, 0.95],
                'f' => fill(column).unwrap_or(EMPTY),
                'h' => fill(column).map_or(EMPTY, |[r, g, b, a]| {
                    [(r + 0.35).min(1.0), (g + 0.35).min(1.0), (b + 0.3).min(1.0), a]
                }),
                'b' => [0.95, 0.92, 0.84, 1.0],
                _ => continue,
            };
            ui.rect(x + column as f32, y + row as f32, 1.0, 1.0, color);
        }
    }
}

const HEART: [&str; 6] = [
    ".oo.oo.",
    "ohfofho",
    "offffff",
    ".offfo.",
    "..ofo..",
    "...o...",
];
const DRUMSTICK: [&str; 6] = [
    "...ooo.",
    "..ohffo",
    "..offfo",
    ".offfo.",
    "obooo..",
    "bo.....",
];
const SHIELD: [&str; 6] = [
    "oo...oo",
    "ohfofho",
    "offffff",
    ".offfo.",
    ".offfo.",
    "..ooo..",
];
const DROP: [&str; 6] = [
    "..o...",
    ".ofo..",
    "ohffo.",
    "offfo.",
    "offfo.",
    ".ooo..",
];
const FLAME_ICON: [&str; 6] = [
    "..o...",
    ".ofo..",
    ".offo.",
    "ohffo.",
    "offffo",
    ".oooo.",
];
const BUBBLE: [&str; 6] = [
    ".oooo.",
    "ohhffo",
    "ohfffo",
    "offffo",
    "offffo",
    ".oooo.",
];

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
    /// Открытая страница меню паузы.
    pub pause_page: PausePage,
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
    // Бумажная рамка вокруг картинки (сама картинка — под интерфейсом, её не закрывать).
    let border = 5.0;
    let strip = |ui: &mut UiBuilder, rect: Rect| {
        ui.rect(rect.x, rect.y, rect.w, rect.h, PAPER);
    };
    let outer = Rect {
        x: x - border,
        y: y - TITLE_HEIGHT - 4.0,
        w: w + 2.0 * border,
        h: h + TITLE_HEIGHT + 4.0 + border,
    };
    ui.rect(outer.x + 2.0, outer.y + outer.h, outer.w - 1.0, 2.0, [0.0, 0.0, 0.0, 0.3]);
    notched_outline(ui, outer, INK);
    strip(ui, Rect { x: outer.x + 1.0, y: outer.y + 1.0, w: outer.w - 2.0, h: y - outer.y - 1.0 });
    strip(ui, Rect { x: outer.x + 1.0, y: y + h, w: outer.w - 2.0, h: border - 1.0 });
    strip(ui, Rect { x: outer.x + 1.0, y, w: border - 1.0, h });
    strip(ui, Rect { x: x + w, y, w: border - 1.0, h });
    ui.frame(x - 1.0, y - 1.0, w + 2.0, h + 2.0, 1.0, INK_FADED);
    let title = format!("Карта  {} блок/пикс.", map.scale);
    ui.text(x, y - TITLE_HEIGHT + 1.0, &title, INK);
    if map.building {
        ui.text(
            x + w - UiBuilder::text_width("Строится..."),
            y - TITLE_HEIGHT + 1.0,
            "Строится...",
            INK_RED,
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
    let lines = [Some(hint), map.hover];
    let width = lines
        .iter()
        .flatten()
        .map(|line| UiBuilder::text_width(line))
        .fold(0.0, f32::max);
    let count = lines.iter().flatten().count() as f32;
    let notes = Rect {
        x: ((size.0 - width) / 2.0).floor() - 5.0,
        y: y + h + border + 3.0,
        w: width + 10.0,
        h: count * 10.0 + 6.0,
    };
    draw_paper(ui, notes, 1.0);
    for (row, line) in lines.iter().flatten().enumerate() {
        let color = if row == 0 { INK_FADED } else { INK };
        ui.text(notes.x + 5.0, notes.y + 4.0 + row as f32 * 10.0, line, color);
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

/// Страница меню паузы.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PausePage {
    #[default]
    Main,
    Settings,
    /// Погода (творческий режим).
    Weather,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PauseAction {
    Resume,
    /// Перейти на страницу паузы (`Main` — назад).
    Open(PausePage),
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
    // В окне инвентаря свой хотбар: полосы и хотбар внизу экрана его бы дублировали.
    let bars = !matches!(view.screen, Screen::Map | Screen::Inventory);
    if let Some(vitals) = view.vitals.filter(|_| bars) {
        draw_vitals(ui, size, vitals);
        draw_defense(ui, size, view.inventory.defense());
        // Над сытостью — неполные запасы снизу вверх: воздух, вода, тепло.
        let needs: [(Option<u8>, &[&str], Color); 3] = [
            (view.air, &BUBBLE, [0.45, 0.68, 0.95, 1.0]),
            (view.water, &DROP, [0.2, 0.42, 0.9, 1.0]),
            (view.warmth, &FLAME_ICON, [0.95, 0.58, 0.18, 1.0]),
        ];
        let mut row = 0;
        for (value, mask, color) in needs {
            if let Some(value) = value {
                draw_need(ui, size, row, value, mask, color);
                row += 1;
            }
        }
    }
    // На экране карты хотбар не нужен и мешал бы подписям.
    if bars {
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
    // Не шире промежутка до хотбара: строки не заходят под название предмета над ним.
    let width = (hotbar_slot(size, 0).x - 12.0).clamp(160.0, 360.0);
    let input_y = size.1 - SLOT - 8.0 - CHAT_LINE - 4.0;
    if let Some(input) = input {
        let field = Rect {
            x: 2.0,
            y: input_y - 3.0,
            w: width,
            h: CHAT_LINE + 3.0,
        };
        draw_paper(ui, field, 1.0);
        let text = format!("> {input}");
        // Длинное сообщение прокручивается: виден конец.
        let fits = ((width - 12.0) / 6.0) as usize;
        let count = text.chars().count();
        let shown: String = text.chars().skip(count.saturating_sub(fits)).collect();
        ui.text(5.0, input_y, &shown, INK);
        let caret = 5.0 + UiBuilder::text_width(&shown) + 1.0;
        ui.rect(caret, input_y, 1.0, UiBuilder::LINE_HEIGHT, INK);
    }
    let mut y = input_y - CHAT_LINE - 2.0;
    for (line, alpha) in lines.iter().rev() {
        if y < size.1 * 0.35 {
            break;
        }
        let shown = fit_text(line, width - 8.0);
        // Строки — на полупрозрачной полосе бумаги, гаснут вместе с ней.
        ui.rect(2.0, y - 2.0, width, CHAT_LINE, with_alpha(PAPER, 0.78 * alpha));
        ui.rect(2.0, y - 2.0, 1.0, CHAT_LINE, with_alpha(INK_FADED, *alpha));
        ui.text(5.0, y, &shown, with_alpha(INK, *alpha));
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
    // Полоса бумаги под слотами.
    let first = hotbar_slot(size, 0);
    draw_paper(
        ui,
        Rect {
            x: first.x - 3.0,
            y: first.y - 3.0,
            w: HOTBAR_SLOTS as f32 * SLOT + 6.0,
            h: SLOT + 6.0,
        },
        1.0,
    );
    for index in 0..HOTBAR_SLOTS {
        let slot = hotbar_slot(size, index);
        draw_slot(ui, slot, view.inventory.slots[index], !view.creative);
    }
    // Выбранный слот обведён чернилами и красной рамкой внутри.
    let selected = hotbar_slot(size, view.inventory.selected);
    notched_outline(
        ui,
        Rect {
            x: selected.x - 2.0,
            y: selected.y - 2.0,
            w: SLOT + 4.0,
            h: SLOT + 4.0,
        },
        INK,
    );
    ui.frame(selected.x - 1.0, selected.y - 1.0, SLOT + 2.0, SLOT + 2.0, 2.0, INK_RED);

    let label = view.notice.or_else(|| {
        view.inventory
            .selected_stack()
            .map(|stack| stack.item.def().name)
    });
    if view.selection_label > 0.0
        && let Some(name) = label
    {
        let width = UiBuilder::text_width(name);
        let x = ((size.0 - width) / 2.0).floor();
        // Рядов значков над хотбаром: слева сердца и броня, справа сытость и запасы.
        let bars = match view.vitals {
            None => 0.0,
            Some(_) => {
                let left = 1 + usize::from(view.inventory.defense() > 0);
                let needs = [view.air, view.water, view.warmth];
                let right = 1 + needs.iter().flatten().count();
                left.max(right) as f32 * 9.0
            }
        };
        let y = selected.y - 17.0 - bars;
        // Ярлычок из бумаги с названием предмета.
        let tag = Rect {
            x: x - 4.0,
            y: y - 3.0,
            w: width + 8.0,
            h: UiBuilder::LINE_HEIGHT + 6.0,
        };
        draw_paper(ui, tag, view.selection_label);
        ui.text(x, y, name, with_alpha(INK, view.selection_label));
    }
}

/// Здоровье (сердца) и сытость (окорочка) — по 10 значков, каждый на 2 единицы.
fn draw_vitals(ui: &mut UiBuilder, size: (f32, f32), (health, food): (u8, u8)) {
    let first = hotbar_slot(size, 0);
    let last = hotbar_slot(size, HOTBAR_SLOTS - 1);
    let y = first.y - 12.0;
    for index in 0..10u8 {
        let heart_x = first.x - 2.0 + index as f32 * 8.0;
        let food_x = last.x + last.w - 5.0 - index as f32 * 8.0;
        draw_pip(ui, (heart_x, y), &HEART, health, index, [0.86, 0.12, 0.1, 1.0], false);
        draw_pip(ui, (food_x, y), &DRUMSTICK, food, index, [0.76, 0.42, 0.18, 1.0], true);
    }
}

/// Защита брони над сердцами: 10 значков по 2 очка, без брони полосы нет.
fn draw_defense(ui: &mut UiBuilder, size: (f32, f32), defense: u8) {
    if defense == 0 {
        return;
    }
    let first = hotbar_slot(size, 0);
    let y = first.y - 21.0;
    for index in 0..10u8 {
        let x = first.x - 2.0 + index as f32 * 8.0;
        draw_pip(ui, (x, y), &SHIELD, defense, index, [0.72, 0.74, 0.8, 1.0], false);
    }
}

/// Запас над полосой сытости (`row` — ряд снизу): по значку на единицу, пустые — тёмные,
/// чтобы было видно, сколько осталось.
fn draw_need(ui: &mut UiBuilder, size: (f32, f32), row: usize, value: u8, mask: &[&str], color: Color) {
    let last = hotbar_slot(size, HOTBAR_SLOTS - 1);
    let y = last.y - 21.0 - row as f32 * 9.0;
    for index in 0..10u8 {
        let x = last.x + last.w - 4.0 - index as f32 * 8.0;
        draw_mask(ui, (x, y), mask, |_| (index < value).then_some(color));
    }
}

/// Значок полосы: полный, половинка (левая часть или, у отражённой полосы сытости, правая)
/// или пустой.
fn draw_pip(
    ui: &mut UiBuilder,
    at: (f32, f32),
    mask: &[&str],
    value: u8,
    index: u8,
    color: Color,
    mirrored: bool,
) {
    let filled = value.saturating_sub(index * 2).min(2);
    draw_mask(ui, at, mask, |column| {
        let half = if mirrored { column >= 3 } else { column <= 3 };
        (filled == 2 || (filled == 1 && half)).then_some(color)
    });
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
    ui.rect(0.0, 0.0, size.0, size.1, [0.4, 0.02, 0.0, 0.55]);
    let button = respawn_button(size);
    let content = Rect {
        y: button.y - 20.0,
        h: button.h + 20.0,
        ..button
    };
    draw_sheet(ui, content, Some("Вы погибли"));
    let text = "Вещи остались на месте гибели";
    let x = ((size.0 - UiBuilder::text_width(text)) / 2.0).floor();
    ui.text(x, content.y + 2.0, text, INK_FADED);
    let buttons = [Button::new(button, "Возродиться", ())];
    draw_buttons(ui, &buttons, mouse);
}

fn draw_slot(ui: &mut UiBuilder, slot: Rect, stack: Option<ItemStack>, show_count: bool) {
    draw_inset(ui, slot, SLOT_FILL);
    if let Some(stack) = stack {
        draw_stack(ui, slot.x + 2.0, slot.y + 2.0, stack, show_count);
    }
}

fn draw_stack(ui: &mut UiBuilder, x: f32, y: f32, stack: ItemStack, show_count: bool) {
    let (parts, count) = stack.item.icon_parts();
    for part in &parts[..count] {
        ui.icon_part(x, y, ICON, stack.item.icon_layer(), *part);
    }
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
    draw_paper(ui, panel, 1.0);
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
    ui.text(layout.grid.0, panel.y + PANEL_PADDING, title, INK);
    // Подпись рюкзака над его сеткой (у палитры — сетка предметов сразу под заголовком).
    if station.is_some() {
        ui.rect(
            layout.grid.0,
            layout.grid.1 - CRAFT_GAP / 2.0 - 1.0,
            HOTBAR_SLOTS as f32 * SLOT,
            1.0,
            with_alpha(INK_FADED, 0.5),
        );
    }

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
                draw_inset(
                    ui,
                    Rect {
                        x: fx - 1.0,
                        y: fy - 1.0,
                        w: 10.0,
                        h: 14.0,
                    },
                    SLOT_FILL,
                );
                let flame = (12.0 * burn).round();
                ui.rect(fx, fy + 12.0 - flame, 8.0, flame, FLAME);
                if flame >= 3.0 {
                    ui.rect(fx + 2.0, fy + 13.0 - flame, 4.0, flame - 3.0, YELLOW);
                }
                // Стрелка к результату заполняется по готовности предмета.
                let (ax, ay) = (input.x + 1.5 * SLOT, output.y + SLOT / 2.0 - 1.0);
                draw_arrow(ui, ax, ay, 2.0 * SLOT);
                ui.rect(ax, ay, (progress * 2.0 * SLOT).round(), 3.0, INK_RED);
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

/// Стрелка вправо длиной `length`, нарисованная чернилами.
fn draw_arrow(ui: &mut UiBuilder, x: f32, y: f32, length: f32) {
    ui.rect(x, y, length, 3.0, INK_FADED);
    ui.rect(x + length - 2.0, y - 2.0, 2.0, 7.0, INK_FADED);
    ui.rect(x + length, y - 1.0, 2.0, 5.0, INK_FADED);
}

/// Подсказка у курсора — клочок бумаги с подписью.
fn draw_tooltip(ui: &mut UiBuilder, (x, y): (f32, f32), text: &str) {
    let rect = Rect {
        x: x + 8.0,
        y: y - 14.0,
        w: UiBuilder::text_width(text) + 8.0,
        h: UiBuilder::LINE_HEIGHT + 7.0,
    };
    draw_paper(ui, rect, 1.0);
    ui.text(rect.x + 4.0, rect.y + 4.0, text, INK);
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

/// Заголовки колонок страницы настроек: центр по x, y и текст.
pub type ColumnTitles = [(f32, f32, &'static str); 2];

/// Сколько первых строк `settings_rows` относятся к игре (остальные — графика).
const GAME_SETTINGS: usize = 4;

/// Настройки двумя колонками «Игра» и «Графика» по центру экрана с действием `back` под
/// ними — общие для паузы и главного меню. Возвращает кнопки и заголовки колонок.
pub fn settings_page<A: Copy>(
    size: (f32, f32),
    settings: &Settings,
    wrap: impl Fn(SettingChange) -> A,
    back: A,
) -> (Vec<Button<A>>, ColumnTitles) {
    const WIDTH: f32 = 180.0;
    const GAP: f32 = 16.0;
    let mut graphics = settings_rows(settings, wrap);
    let game: Vec<_> = graphics.drain(..GAME_SETTINGS).collect();
    let rows = graphics.len().max(game.len());
    let total = column_height(rows) + BUTTON_GAP + 14.0 + BUTTON_HEIGHT + 4.0;
    let left = ((size.0 - 2.0 * WIDTH - GAP) / 2.0).floor();
    let top = ((size.1 - total) / 2.0).floor() + 14.0;
    let right = left + WIDTH + GAP;
    let mut buttons = button_column(game, left, top, WIDTH);
    buttons.extend(button_column(graphics, right, top, WIDTH));
    let back_y = top + column_height(rows) + BUTTON_GAP + 4.0;
    let back_x = ((size.0 - WIDTH) / 2.0).floor();
    buttons.push(Button::new(
        Rect {
            x: back_x,
            y: back_y,
            w: WIDTH,
            h: BUTTON_HEIGHT,
        },
        "Готово",
        back,
    ));
    let titles = [
        (left + WIDTH / 2.0, top - 12.0, "Игра"),
        (right + WIDTH / 2.0, top - 12.0, "Графика"),
    ];
    (buttons, titles)
}

/// Лист настроек: бумага вокруг кнопок, заголовок и подписи колонок.
pub fn draw_settings_page<A>(
    ui: &mut UiBuilder,
    buttons: &[Button<A>],
    titles: &ColumnTitles,
    mouse: Option<(f32, f32)>,
) {
    if let Some(content) = union(buttons.iter().map(|button| button.rect)) {
        let content = Rect {
            y: content.y - 14.0,
            h: content.h + 14.0,
            ..content
        };
        draw_sheet(ui, content, Some("Настройки"));
    }
    for &(center, y, title) in titles {
        let x = (center - UiBuilder::text_width(title) / 2.0).floor();
        ui.text(x, y, title, INK_FADED);
    }
    draw_buttons(ui, buttons, mouse);
}

/// Строки настроек — общие для паузы и главного меню.
pub fn settings_rows<A>(
    settings: &Settings,
    wrap: impl Fn(SettingChange) -> A,
) -> Vec<ButtonRow<A>> {
    let capabilities = crate::renderer::gpu_capabilities();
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
            format!("Непрямой свет: {}", ["выкл", "низкий", "средний", "высокий"][settings.gi as usize]),
            Some((wrap(SettingChange::Gi(-1)), wrap(SettingChange::Gi(1)))),
            None,
        ),
        (
            format!(
                "Отражения: {}",
                match settings.water_reflections.clamp(0, 3) {
                    0 => "небо",
                    1 => "экранные",
                    2 => "мир",
                    // Без аппаратных лучей — сетка блоков, как «мир».
                    _ if capabilities.rays_reflections => "лучи",
                    _ => "лучи (нет в GPU: как мир)",
                }
            ),
            Some((
                wrap(SettingChange::WaterReflections(-1)),
                wrap(SettingChange::WaterReflections(1)),
            )),
            None,
        ),
        (
            format!(
                "Объёмный свет: {}",
                ["выкл", "низкий", "средний", "высокий"][settings.volumetric_light.clamp(0, 3) as usize]
            ),
            Some((
                wrap(SettingChange::VolumetricLight(-1)),
                wrap(SettingChange::VolumetricLight(1)),
            )),
            None,
        ),
        (
            format!(
                "Тени факелов: {}",
                ["выкл", "низкие", "средние", "высокие"][settings.local_shadows.clamp(0, 3) as usize]
            ),
            Some((
                wrap(SettingChange::LocalShadows(-1)),
                wrap(SettingChange::LocalShadows(1)),
            )),
            None,
        ),
        (
            format!(
                "RT факелов: {}",
                match (capabilities.hardware_rays, settings.hardware_rays) {
                    (false, _) => "нет в GPU",
                    (true, true) => "вкл",
                    (true, false) => "выкл",
                }
            ),
            None,
            capabilities
                .hardware_rays
                .then(|| wrap(SettingChange::ToggleHardwareRays)),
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
                "Материалы: {}",
                if settings.materials { "вкл" } else { "выкл" }
            ),
            None,
            Some(wrap(SettingChange::ToggleMaterials)),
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
            format!(
                "Апскейл: {}",
                match (capabilities.metalfx, settings.metalfx) {
                    (false, _) => "нет MetalFX",
                    (true, true) => "MetalFX",
                    (true, false) => "обычный",
                }
            ),
            None,
            capabilities
                .metalfx
                .then(|| wrap(SettingChange::ToggleMetalFx)),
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

/// Кнопки — таблички из плотной бумаги: контур чернилами, светлый верх, тень снизу;
/// наведённая светлее и подписана красными чернилами, недоступная — блёклая. Строка без
/// действия — просто подпись чернилами (значение настройки).
pub fn draw_buttons<A>(ui: &mut UiBuilder, buttons: &[Button<A>], mouse: Option<(f32, f32)>) {
    for button in buttons {
        let rect = button.rect;
        let hovered = button.enabled && mouse.is_some_and(|mouse| rect.contains(mouse));
        let width = UiBuilder::text_width(&button.label);
        let tx = (rect.x + (rect.w - width) / 2.0).floor();
        let ty = (rect.y + (rect.h - UiBuilder::LINE_HEIGHT) / 2.0).floor();
        if button.action.is_none() {
            ui.text(tx, ty, &button.label, INK);
            continue;
        }
        let (fill, outline, text) = match (button.enabled, hovered) {
            (false, _) => (BUTTON_DISABLED, INK_FADED, INK_FADED),
            (true, true) => (BUTTON_HOVER, INK, INK_RED),
            (true, false) => (BUTTON, INK, INK),
        };
        notched_outline(ui, rect, outline);
        let Rect { x, y, w, h } = rect;
        ui.rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, fill);
        ui.rect(x + 1.0, y + 1.0, w - 2.0, 1.0, with_alpha(PAPER_LIGHT, 0.9));
        ui.rect(x + 1.0, y + h - 2.0, w - 2.0, 1.0, PAPER_SHADE);
        // Нажатая на вид кнопка: текст на пиксель ниже.
        let lift = if hovered { 1.0 } else { 0.0 };
        ui.text(tx, ty + lift, &button.label, text);
        if hovered && rect.w > width + 24.0 {
            ui.text(x + 5.0, ty + lift, ">", INK_RED);
            ui.text(x + w - 10.0, ty + lift, "<", INK_RED);
        }
    }
}

/// Строка текста по центру экрана по горизонтали.
pub fn draw_centered(ui: &mut UiBuilder, y: f32, text: &str, color: Color) {
    let x = ((ui.size().0 - UiBuilder::text_width(text)) / 2.0).floor();
    ui.text(x, y.floor(), text, color);
}

/// Ширина колонки кнопок паузы.
const PAUSE_COLUMN_WIDTH: f32 = 180.0;

/// Кнопки страницы паузы и, у настроек, заголовки колонок.
fn pause_buttons(
    size: (f32, f32),
    page: PausePage,
    settings: &Settings,
    weather: Option<&WeatherHud>,
    network: Option<&str>,
) -> (Vec<Button<PauseAction>>, Option<ColumnTitles>) {
    const WIDTH: f32 = PAUSE_COLUMN_WIDTH;
    let back = PauseAction::Open(PausePage::Main);
    let rows = match (page, weather) {
        (PausePage::Settings, _) => {
            let (buttons, titles) =
                settings_page(size, settings, PauseAction::Setting, back);
            return (buttons, Some(titles));
        }
        (PausePage::Weather, Some(weather)) => {
            let mut rows = weather_rows(weather);
            rows.push(("Готово".into(), None, Some(back)));
            rows
        }
        _ => {
            let mut rows: Vec<ButtonRow<PauseAction>> = vec![
                ("Продолжить".into(), None, Some(PauseAction::Resume)),
                (
                    "Настройки".into(),
                    None,
                    Some(PauseAction::Open(PausePage::Settings)),
                ),
            ];
            if weather.is_some() {
                rows.push((
                    "Погода".into(),
                    None,
                    Some(PauseAction::Open(PausePage::Weather)),
                ));
            }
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
                "Сохранить и выйти".into(),
                None,
                Some(PauseAction::ToMenu),
            ));
            rows
        }
    };
    let total = column_height(rows.len());
    let top = ((size.1 - total) / 2.0).floor() + 10.0;
    let x = ((size.0 - WIDTH) / 2.0).floor();
    (button_column(rows, x, top, WIDTH), None)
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
    page: PausePage,
    settings: &Settings,
    weather: Option<&WeatherHud>,
    network: Option<&str>,
    point: (f32, f32),
) -> Option<PauseAction> {
    button_at(&pause_buttons(size, page, settings, weather, network).0, point)
}

fn draw_pause(ui: &mut UiBuilder, size: (f32, f32), view: &HudView) {
    ui.rect(0.0, 0.0, size.0, size.1, DIM);
    let (buttons, titles) = pause_buttons(
        size,
        view.pause_page,
        view.settings,
        view.weather.as_ref(),
        view.network.as_deref(),
    );
    if let Some(titles) = titles {
        draw_settings_page(ui, &buttons, &titles, view.mouse);
        return;
    }
    let title = match view.pause_page {
        PausePage::Weather => "Погода",
        _ => "Пауза",
    };
    if let Some(content) = union(buttons.iter().map(|button| button.rect)) {
        draw_sheet(ui, content, Some(title));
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
        7 => (Screen::Paused, false, (size.0 / 2.0 - 100.0, size.1 / 2.0)),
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
        network: (variant == 2).then(String::new),
        pause_page: match variant {
            6 => PausePage::Weather,
            7 => PausePage::Settings,
            _ => PausePage::Main,
        },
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
        let pages = [PausePage::Main, PausePage::Settings, PausePage::Weather];
        for (weather, network) in [
            (None, Some("")),
            (Some(&weather), Some("192.168.1.5:24680")),
            (None, None),
        ] {
            for page in pages {
                let (buttons, _) = pause_buttons(SIZE, page, &settings, weather, network);
                for button in &buttons {
                    assert!(button.rect.x >= 0.0 && button.rect.x + button.rect.w <= SIZE.0);
                    assert!(button.rect.y >= 0.0 && button.rect.y + button.rect.h <= SIZE.1);
                    assert_eq!(
                        pause_action(SIZE, page, &settings, weather, network, center(button.rect)),
                        button.action
                    );
                }
                let has = |action| buttons.iter().any(|button| button.action == Some(action));
                // Страница погоды без творческого режима откатывается на главную.
                let main = page == PausePage::Main
                    || (page == PausePage::Weather && weather.is_none());
                if main {
                    assert_eq!(has(PauseAction::OpenToNetwork), network == Some(""));
                    assert!(has(PauseAction::ToMenu));
                    assert_eq!(
                        has(PauseAction::Open(PausePage::Weather)),
                        weather.is_some()
                    );
                } else {
                    assert!(has(PauseAction::Open(PausePage::Main)));
                }
                let weather_buttons = buttons
                    .iter()
                    .filter(|button| matches!(button.action, Some(PauseAction::Weather(_))))
                    .count();
                // Шесть строк: четыре с «−»/«+» и две кнопки.
                let expected = page == PausePage::Weather && weather.is_some();
                assert_eq!(weather_buttons, if expected { 10 } else { 0 });
            }
        }
    }
}
