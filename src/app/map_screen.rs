//! Экран карты мира: запрос и показ изображения, масштаб, метки, телепорт (творческий
//! режим), сохранение. В выживании видно только разведанное.

use super::*;
use crate::net::protocol::MAX_MARK_LABEL;

/// Флажок под курсором — ближе стольких пикселей картинки карты.
const FLAG_PICK: f32 = 5.0;

/// Карта мира: масштаб, готовая и строящаяся картинка, каталог для PNG, разведанное и метки.
pub(super) struct MapScreen {
    /// Куда сохранять картинки карты.
    pub(super) dir: PathBuf,
    /// Блоков на пиксель карты.
    pub(super) scale: i32,
    /// Картинка на экране и её пиксели (для PNG).
    pub(super) shown: Option<(MapView, Vec<u8>)>,
    /// Строящаяся картинка.
    pub(super) job: Option<(MapView, mpsc::Receiver<Vec<u8>>)>,
    /// Разведанная часть мира (с сервера) — карта в выживании показывает только её.
    pub(super) exploration: Exploration,
    /// Пришли новые разведанные области, пока строилась карта, — перестроить.
    pub(super) stale: bool,
    /// Кровать, стоянка спальника и место последней смерти (с сервера).
    pub(super) bed: Option<IVec3>,
    pub(super) camp: Option<IVec3>,
    pub(super) death: Option<IVec3>,
    /// Общие метки карты: флажки и костры.
    pub(super) marks: Vec<WorldMark>,
    /// Набираемая подпись флажка: его столбец и текст.
    pub(super) editing: Option<(IVec2, String)>,
}

impl State {
    /// Карта мира вокруг игрока: строится в фоновом потоке, показывается, когда готова.
    pub(super) fn open_map(&mut self) {
        self.map.editing = None;
        self.set_screen(Screen::Map);
        self.request_map();
    }

    pub(super) fn request_map(&mut self) {
        let feet = self.player.position.floor().as_ivec3();
        let view = MapView {
            center: IVec2::new(feet.x, feet.z),
            scale: self.map.scale,
            size: MAP_SIZE,
        };
        let generator = self.generator.clone();
        let fog = (!self.gameplay.is_creative()).then(|| self.map.exploration.clone());
        let (sender, receiver) = mpsc::channel();
        self.map.stale = false;
        std::thread::Builder::new()
            .name("map".into())
            .spawn(move || {
                let _ = sender.send(map::render(&generator, view, fog.as_ref()));
            })
            .expect("Не удалось запустить поток карты");
        self.map.job = Some((view, receiver));
    }

    /// Готовая картинка карты — на экран.
    pub(super) fn poll_map(&mut self) {
        let Some((view, receiver)) = &self.map.job else {
            // Разведали ещё — перестроить, когда прежняя картинка готова.
            if self.map.stale && self.screen == Screen::Map {
                self.request_map();
            }
            return;
        };
        if let Ok(pixels) = receiver.try_recv() {
            self.renderer.set_map_image(&pixels);
            self.map.shown = Some((*view, pixels));
            self.map.job = None;
        }
    }

    pub(super) fn zoom_map(&mut self, steps: i32) {
        let scale = if steps > 0 {
            self.map.scale * 2
        } else {
            self.map.scale / 2
        };
        self.map.scale = scale.clamp(1, 32);
        self.request_map();
    }

    /// Клик по карте: телепорт в эту точку над рельефом, в полёте — чанки ещё грузятся.
    pub(super) fn teleport_on_map(&mut self, point: (f32, f32)) {
        let size = self.renderer.ui_begin().size();
        let (Some((view, _)), Some((px, py))) =
            (&self.map.shown, hud::map_pixel(size, point, MAP_SIZE))
        else {
            return;
        };
        let block = view.block_at(px, py);
        let ground = self.generator.surface_level(block.x, block.y);
        self.player.teleport(Vec3::new(
            block.x as f32 + 0.5,
            ground as f32 + 3.0,
            block.y as f32 + 0.5,
        ));
        if !self.player.flying {
            self.player.toggle_flying();
        }
        self.set_screen(Screen::Playing);
        self.notify(format!("Телепорт: {} {}", block.x, block.y));
    }

    /// Текущая картинка карты — PNG в папку мира.
    pub(super) fn save_map(&mut self) {
        let Some((view, pixels)) = &self.map.shown else {
            return;
        };
        let name = format!(
            "map_{}_{}_x{}.png",
            view.center.x, view.center.y, view.scale
        );
        if let Err(err) = std::fs::create_dir_all(&self.map.dir) {
            tracing::error!("Не удалось создать каталог для карты: {err}");
        }
        let path = self.map.dir.join(&name);
        match map::save_png(&path, view.size, pixels) {
            Ok(()) => self.notify(format!("Карта сохранена: {name}")),
            Err(err) => tracing::error!("Не удалось сохранить карту: {err}"),
        }
    }

    /// Описание точки под курсором на карте.
    pub(super) fn map_hover(&self) -> Option<String> {
        let size = self.renderer.ui_begin().size();
        let (view, _) = self.map.shown.as_ref()?;
        let (px, py) = hud::map_pixel(size, self.ui_cursor()?, MAP_SIZE)?;
        let block = view.block_at(px, py);
        if !self.gameplay.is_creative() && !self.map.exploration.block_explored(block.x, block.y) {
            return Some(format!("{} {}  не разведано", block.x, block.y));
        }
        Some(format!(
            "{} {}  {}",
            block.x,
            block.y,
            self.generator.describe(block.x, block.y)
        ))
    }

    /// Метки на картинке карты (в её пикселях): флажки и костры (общие), кровать, стоянка
    /// спальника и место смерти.
    pub(super) fn map_marks(&self) -> Vec<(f32, f32, hud::MapMark)> {
        let Some((view, _)) = &self.map.shown else {
            return Vec::new();
        };
        let shared = self.map.marks.iter().map(|mark| {
            let kind = match mark.kind {
                MarkKind::Flag => hud::MapMark::Flag,
                MarkKind::Camp => hud::MapMark::Camp,
            };
            (Some(mark.pos), kind)
        });
        shared
            .chain([
                (self.map.bed, hud::MapMark::Bed),
                (self.map.camp, hud::MapMark::Bedroll),
                (self.map.death, hud::MapMark::Death),
            ])
            .filter_map(|(cell, mark)| {
                let cell = cell?;
                let (px, py) = view.pixel_of(cell.x as f32 + 0.5, cell.z as f32 + 0.5);
                Some((px, py, mark))
            })
            .collect()
    }

    /// ПКМ по карте: флажок рядом с курсором убирается, иначе ставится новый.
    pub(super) fn toggle_map_flag(&mut self, point: (f32, f32)) {
        let size = self.renderer.ui_begin().size();
        let (Some((view, _)), Some((px, py))) =
            (&self.map.shown, hud::map_pixel(size, point, MAP_SIZE))
        else {
            return;
        };
        let near = self
            .map
            .marks
            .iter()
            .filter(|mark| mark.kind == MarkKind::Flag)
            .find(|mark| {
                let (fx, fy) = view.pixel_of(mark.pos.x as f32 + 0.5, mark.pos.z as f32 + 0.5);
                (fx - px).abs() <= FLAG_PICK && (fy - py).abs() <= FLAG_PICK
            });
        let action = match near {
            Some(flag) => Action::RemoveMark(IVec2::new(flag.pos.x, flag.pos.z)),
            None => {
                // Новый флажок сразу можно подписать: Enter — готово, Esc — без подписи.
                let column = view.block_at(px, py);
                self.map.editing = Some((column, String::new()));
                Action::AddMark(column)
            }
        };
        self.act(action);
    }

    /// Флажок ближе `FLAG_PICK` к курсору на карте.
    fn hovered_flag(&self) -> Option<&WorldMark> {
        let size = self.renderer.ui_begin().size();
        let (view, _) = self.map.shown.as_ref()?;
        let (px, py) = hud::map_pixel(size, self.ui_cursor()?, MAP_SIZE)?;
        self.map
            .marks
            .iter()
            .filter(|mark| mark.kind == MarkKind::Flag)
            .find(|mark| {
                let (fx, fy) = view.pixel_of(mark.pos.x as f32 + 0.5, mark.pos.z as f32 + 0.5);
                (fx - px).abs() <= FLAG_PICK && (fy - py).abs() <= FLAG_PICK
            })
    }

    /// Enter на карте: подписать флажок под курсором (прежняя подпись — для правки).
    pub(super) fn edit_hovered_flag(&mut self) {
        if let Some(flag) = self.hovered_flag() {
            let column = IVec2::new(flag.pos.x, flag.pos.z);
            self.map.editing = Some((column, flag.label.clone()));
        }
    }

    /// Клавиша при наборе подписи: текст, стирание, Enter — отправить, Esc — бросить.
    pub(super) fn map_label_key(&mut self, code: KeyCode, text: Option<&str>) {
        let Some((column, label)) = &mut self.map.editing else {
            return;
        };
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let message = ClientMessage::LabelMark {
                    column: *column,
                    label: label.trim().to_string(),
                };
                self.net.link.send(message);
                self.map.editing = None;
            }
            KeyCode::Escape => self.map.editing = None,
            KeyCode::Backspace => {
                label.pop();
            }
            _ => {
                for c in text.unwrap_or_default().chars() {
                    if label.chars().count() < MAX_MARK_LABEL
                        && (c == ' ' || (!c.is_control() && has_glyph(c)))
                    {
                        label.push(c);
                    }
                }
            }
        }
    }

    /// Подписи флажков на картинке карты; набираемая — вместо прежней.
    pub(super) fn map_labels(&self) -> Vec<hud::MapLabel> {
        let Some((view, _)) = &self.map.shown else {
            return Vec::new();
        };
        let editing = self.map.editing.as_ref();
        let mut labels: Vec<hud::MapLabel> = self
            .map
            .marks
            .iter()
            .filter(|mark| mark.kind == MarkKind::Flag)
            .filter(|mark| editing.is_none_or(|(column, _)| *column != IVec2::new(mark.pos.x, mark.pos.z)))
            .map(|mark| {
                let (px, py) = view.pixel_of(mark.pos.x as f32 + 0.5, mark.pos.z as f32 + 0.5);
                hud::MapLabel {
                    px,
                    py,
                    text: mark.label.clone(),
                    editing: false,
                }
            })
            .collect();
        if let Some((column, text)) = editing {
            let (px, py) = view.pixel_of(column.x as f32 + 0.5, column.y as f32 + 0.5);
            labels.push(hud::MapLabel {
                px,
                py,
                text: text.clone(),
                editing: true,
            });
        }
        labels
    }

    /// На верх самого высокого твёрдого блока под (или над) игроком.
    pub(super) fn teleport_to_surface(&mut self) {
        let column = self.player.position.floor().as_ivec3();
        let top = (WORLD_MIN_Y..WORLD_MAX_Y)
            .rev()
            .map(|y| IVec3::new(column.x, y, column.z))
            .find(|cell| self.world.block(*cell).is_solid());
        if let Some(top) = top {
            let feet = self.player.position.with_y(top.y as f32 + 1.0);
            self.player.teleport(feet);
            self.notify("На поверхность");
        }
    }
}
