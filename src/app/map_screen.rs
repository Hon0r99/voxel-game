//! Экран карты мира: запрос и показ изображения, масштаб, метки, телепорт (творческий
//! режим), сохранение. В выживании видно только разведанное.

use super::*;

/// Флажок под курсором — ближе стольких пикселей картинки карты.
const FLAG_PICK: f32 = 5.0;

impl State {
    /// Карта мира вокруг игрока: строится в фоновом потоке, показывается, когда готова.
    pub(super) fn open_map(&mut self) {
        self.set_screen(Screen::Map);
        self.request_map();
    }

    pub(super) fn request_map(&mut self) {
        let feet = self.player.position.floor().as_ivec3();
        let view = MapView {
            center: IVec2::new(feet.x, feet.z),
            scale: self.map_scale,
            size: MAP_SIZE,
        };
        let generator = self.generator.clone();
        let fog = (!self.gameplay.is_creative()).then(|| self.exploration.clone());
        let (sender, receiver) = mpsc::channel();
        self.map_stale = false;
        std::thread::Builder::new()
            .name("map".into())
            .spawn(move || {
                let _ = sender.send(map::render(&generator, view, fog.as_ref()));
            })
            .expect("Не удалось запустить поток карты");
        self.map_job = Some((view, receiver));
    }

    /// Готовая картинка карты — на экран.
    pub(super) fn poll_map(&mut self) {
        let Some((view, receiver)) = &self.map_job else {
            // Разведали ещё — перестроить, когда прежняя картинка готова.
            if self.map_stale && self.screen == Screen::Map {
                self.request_map();
            }
            return;
        };
        if let Ok(pixels) = receiver.try_recv() {
            self.renderer.set_map_image(&pixels);
            self.map_shown = Some((*view, pixels));
            self.map_job = None;
        }
    }

    pub(super) fn zoom_map(&mut self, steps: i32) {
        let scale = if steps > 0 {
            self.map_scale * 2
        } else {
            self.map_scale / 2
        };
        self.map_scale = scale.clamp(1, 32);
        self.request_map();
    }

    /// Клик по карте: телепорт в эту точку над рельефом, в полёте — чанки ещё грузятся.
    pub(super) fn teleport_on_map(&mut self, point: (f32, f32)) {
        let size = self.renderer.ui_begin().size();
        let (Some((view, _)), Some((px, py))) =
            (&self.map_shown, hud::map_pixel(size, point, MAP_SIZE))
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
        let Some((view, pixels)) = &self.map_shown else {
            return;
        };
        let name = format!(
            "map_{}_{}_x{}.png",
            view.center.x, view.center.y, view.scale
        );
        if let Err(err) = std::fs::create_dir_all(&self.map_dir) {
            tracing::error!("Не удалось создать каталог для карты: {err}");
        }
        let path = self.map_dir.join(&name);
        match map::save_png(&path, view.size, pixels) {
            Ok(()) => self.notify(format!("Карта сохранена: {name}")),
            Err(err) => tracing::error!("Не удалось сохранить карту: {err}"),
        }
    }

    /// Описание точки под курсором на карте.
    pub(super) fn map_hover(&self) -> Option<String> {
        let size = self.renderer.ui_begin().size();
        let (view, _) = self.map_shown.as_ref()?;
        let (px, py) = hud::map_pixel(size, self.ui_cursor()?, MAP_SIZE)?;
        let block = view.block_at(px, py);
        if !self.gameplay.is_creative() && !self.exploration.block_explored(block.x, block.y) {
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
        let Some((view, _)) = &self.map_shown else {
            return Vec::new();
        };
        let shared = self.world_marks.iter().map(|mark| {
            let kind = match mark.kind {
                MarkKind::Flag => hud::MapMark::Flag,
                MarkKind::Camp => hud::MapMark::Camp,
            };
            (Some(mark.pos), kind)
        });
        shared
            .chain([
                (self.bed_mark, hud::MapMark::Bed),
                (self.camp_mark, hud::MapMark::Bedroll),
                (self.death_mark, hud::MapMark::Death),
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
            (&self.map_shown, hud::map_pixel(size, point, MAP_SIZE))
        else {
            return;
        };
        let near = self
            .world_marks
            .iter()
            .filter(|mark| mark.kind == MarkKind::Flag)
            .find(|mark| {
                let (fx, fy) = view.pixel_of(mark.pos.x as f32 + 0.5, mark.pos.z as f32 + 0.5);
                (fx - px).abs() <= FLAG_PICK && (fy - py).abs() <= FLAG_PICK
            });
        let action = match near {
            Some(flag) => Action::RemoveMark(IVec2::new(flag.pos.x, flag.pos.z)),
            None => Action::AddMark(view.block_at(px, py)),
        };
        self.act(action);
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
