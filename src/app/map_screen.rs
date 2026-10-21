//! Экран карты мира: запрос и показ изображения, масштаб, телепорт, сохранение.

use super::*;

/// Карта мира: масштаб, готовая и строящаяся картинка, каталог для PNG.
pub(super) struct MapScreen {
    /// Куда сохранять картинки карты.
    pub(super) dir: PathBuf,
    /// Блоков на пиксель карты.
    pub(super) scale: i32,
    /// Картинка на экране и её пиксели (для PNG).
    pub(super) shown: Option<(MapView, Vec<u8>)>,
    /// Строящаяся картинка.
    pub(super) job: Option<(MapView, mpsc::Receiver<Vec<u8>>)>,
}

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
            scale: self.map.scale,
            size: MAP_SIZE,
        };
        let generator = self.generator.clone();
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("map".into())
            .spawn(move || {
                let _ = sender.send(map::render(&generator, view));
            })
            .expect("Не удалось запустить поток карты");
        self.map.job = Some((view, receiver));
    }

    /// Готовая картинка карты — на экран.
    pub(super) fn poll_map(&mut self) {
        let Some((view, receiver)) = &self.map.job else {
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
        Some(format!(
            "{} {}  {}",
            block.x,
            block.y,
            self.generator.describe(block.x, block.y)
        ))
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
