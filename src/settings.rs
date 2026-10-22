//! Пользовательские настройки, общие для всех миров: `settings.cfg` в рабочем каталоге.

use std::{fs, io, path::Path};

use crate::{renderer::RenderQuality, world::lod::LodRings};

pub const SETTINGS_FILE: &str = "settings.cfg";

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Радиус загрузки мира в столбцах чанков.
    pub view_distance: i32,
    /// Вертикальный угол обзора в градусах.
    pub fov: i32,
    /// Множитель чувствительности мыши.
    pub sensitivity: f32,
    pub vsync: bool,
    /// Горизонт дальнего рельефа в километрах (`LOD_HORIZONS`), 0 — без дальнего рельефа.
    pub lod_horizon: i32,
    /// Детализация дальнего рельефа: 1 — низкая, 2 — средняя, 3 — высокая.
    pub lod_detail: i32,
    /// Ширина полосы, где чанки растворяются в дальнем рельефе, в чанках (0 — резкий край).
    pub lod_blend: i32,
    /// Затенение углов (SSAO) и контактные тени.
    pub ssao: bool,
    /// Объёмные облака с тенями на земле; иначе — плоский слой.
    pub volumetric_clouds: bool,
    /// Цветокоррекция кадра по времени суток.
    pub color_grading: bool,
    /// Сглаживание краёв (FXAA).
    pub antialiasing: bool,
    /// Эффекты: 2 — полные, 1 — средние (вдвое меньше частиц), 0 — минимум (пятая часть
    /// частиц, без ветра в растительности).
    pub effects: i32,
    /// Разрешение кадра мира в процентах от экрана (интерфейс — всегда в родном).
    pub render_scale: i32,
    /// «Разрешение 3D: авто» — доля подбирается по времени GPU (динамическое разрешение);
    /// `render_scale` — ручное значение, к которому возвращает шаг вниз.
    pub auto_render_scale: bool,
    /// Имя игрока: под ним он входит на сервер, под ним сервер хранит его вещи.
    pub player_name: String,
    /// Адрес последнего сервера сетевой игры.
    pub server_address: String,
}

/// Имя по умолчанию — допустимое для сервера (`server::valid_name`).
pub const DEFAULT_PLAYER_NAME: &str = "Игрок";

impl Default for Settings {
    fn default() -> Self {
        Self {
            view_distance: 12,
            fov: 70,
            sensitivity: 1.0,
            vsync: true,
            lod_horizon: 4,
            lod_detail: 2,
            lod_blend: 2,
            ssao: true,
            volumetric_clouds: true,
            color_grading: true,
            antialiasing: false,
            effects: 2,
            render_scale: 100,
            auto_render_scale: false,
            player_name: DEFAULT_PLAYER_NAME.to_string(),
            server_address: String::new(),
        }
    }
}

/// Изменение одной настройки кнопкой «−»/«+» или переключателем — в паузе и в главном меню.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingChange {
    ViewDistance(i32),
    Fov(i32),
    /// Шаг 0.25.
    Sensitivity(i32),
    ToggleVsync,
    /// Шаг по списку `LOD_HORIZONS`.
    LodHorizon(i32),
    LodDetail(i32),
    LodBlend(i32),
    ToggleSsao,
    Effects(i32),
    ToggleClouds,
    ToggleGrading,
    ToggleAntialiasing,
    /// Шаг `RENDER_SCALE_STEP` процентов; за 100 % — «авто».
    RenderScale(i32),
}

impl Settings {
    pub const VIEW_DISTANCE_RANGE: (i32, i32) = (4, 32);
    pub const FOV_RANGE: (i32, i32) = (50, 110);
    pub const SENSITIVITY_RANGE: (f32, f32) = (0.25, 3.0);
    pub const LOD_HORIZONS: [i32; 5] = [0, 1, 2, 4, 8];
    pub const LOD_DETAIL_RANGE: (i32, i32) = (1, 3);
    pub const LOD_BLEND_RANGE: (i32, i32) = (0, 4);
    pub const RENDER_SCALE_RANGE: (i32, i32) = (50, 100);
    pub const RENDER_SCALE_STEP: i32 = 10;

    /// Кольца уровней дальнего рельефа; `None` — он выключен. Кольцо нулевого уровня
    /// (клетка в блок) — 8/16/24 столбца, каждое следующее вдвое шире с вдвое большей клеткой.
    /// Число плиток растёт как квадрат первого кольца: на высокой — в 2.25 раза больше.
    pub fn lod_rings(&self) -> Option<LodRings> {
        (self.lod_horizon > 0).then(|| LodRings {
            first: [8, 16, 24][(self.lod_detail - 1) as usize],
            horizon: self.lod_horizon * 1024 / crate::world::chunk::CHUNK_SIZE as i32,
        })
    }

    /// Читает настройки; отсутствующий файл или неизвестные ключи не ошибка.
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(err) => {
                if err.kind() != io::ErrorKind::NotFound {
                    tracing::warn!("Не удалось прочитать настройки: {err}");
                }
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) {
        if let Err(err) = fs::write(path, self.serialize()) {
            tracing::warn!("Не удалось сохранить настройки: {err}");
        }
    }

    fn serialize(&self) -> String {
        format!(
            "view_distance={}\nfov={}\nsensitivity={}\nvsync={}\n\
             lod_horizon={}\nlod_detail={}\nlod_blend={}\nssao={}\nvolumetric_clouds={}\n\
             color_grading={}\nantialiasing={}\neffects={}\nrender_scale={}\n\
             auto_render_scale={}\nplayer_name={}\nserver_address={}\n",
            self.view_distance,
            self.fov,
            self.sensitivity,
            self.vsync,
            self.lod_horizon,
            self.lod_detail,
            self.lod_blend,
            self.ssao,
            self.volumetric_clouds,
            self.color_grading,
            self.antialiasing,
            self.effects,
            self.render_scale,
            self.auto_render_scale,
            self.player_name,
            self.server_address,
        )
    }

    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "view_distance" => {
                    if let Ok(v) = value.parse() {
                        settings.view_distance = v;
                    }
                }
                "fov" => {
                    if let Ok(v) = value.parse() {
                        settings.fov = v;
                    }
                }
                "sensitivity" => {
                    if let Ok(v) = value.parse() {
                        settings.sensitivity = v;
                    }
                }
                "vsync" => {
                    if let Ok(v) = value.parse() {
                        settings.vsync = v;
                    }
                }
                "lod_horizon" => {
                    if let Ok(v) = value.parse() {
                        settings.lod_horizon = v;
                    }
                }
                "lod_detail" => {
                    if let Ok(v) = value.parse() {
                        settings.lod_detail = v;
                    }
                }
                "lod_blend" => {
                    if let Ok(v) = value.parse() {
                        settings.lod_blend = v;
                    }
                }
                "ssao" => {
                    if let Ok(v) = value.parse() {
                        settings.ssao = v;
                    }
                }
                "volumetric_clouds" => {
                    if let Ok(v) = value.parse() {
                        settings.volumetric_clouds = v;
                    }
                }
                "color_grading" => {
                    if let Ok(v) = value.parse() {
                        settings.color_grading = v;
                    }
                }
                "antialiasing" => {
                    if let Ok(v) = value.parse() {
                        settings.antialiasing = v;
                    }
                }
                "effects" => {
                    if let Ok(v) = value.parse() {
                        settings.effects = v;
                    }
                }
                "render_scale" => {
                    if let Ok(v) = value.parse() {
                        settings.render_scale = v;
                    }
                }
                "auto_render_scale" => {
                    if let Ok(v) = value.parse() {
                        settings.auto_render_scale = v;
                    }
                }
                "player_name" => settings.player_name = value.to_string(),
                "server_address" => settings.server_address = value.to_string(),
                _ => {}
            }
        }
        settings.clamp();
        settings
    }

    /// Применяет изменение в пределах допустимых диапазонов.
    pub fn change(&mut self, change: SettingChange) {
        match change {
            SettingChange::ViewDistance(delta) => self.view_distance += delta,
            SettingChange::Fov(delta) => self.fov += delta,
            SettingChange::Sensitivity(delta) => self.sensitivity += delta as f32 * 0.25,
            SettingChange::ToggleVsync => self.vsync = !self.vsync,
            SettingChange::LodHorizon(delta) => {
                let horizons = Self::LOD_HORIZONS;
                let index = horizons
                    .iter()
                    .position(|&km| km >= self.lod_horizon)
                    .unwrap_or(horizons.len() - 1) as i32;
                let index = (index + delta).clamp(0, horizons.len() as i32 - 1);
                self.lod_horizon = horizons[index as usize];
            }
            SettingChange::LodDetail(delta) => self.lod_detail += delta,
            SettingChange::LodBlend(delta) => self.lod_blend += delta,
            SettingChange::ToggleSsao => self.ssao = !self.ssao,
            SettingChange::Effects(delta) => self.effects += delta,
            SettingChange::ToggleClouds => self.volumetric_clouds = !self.volumetric_clouds,
            SettingChange::ToggleGrading => self.color_grading = !self.color_grading,
            SettingChange::ToggleAntialiasing => self.antialiasing = !self.antialiasing,
            SettingChange::RenderScale(delta) => {
                let max = Self::RENDER_SCALE_RANGE.1;
                if self.auto_render_scale {
                    // Из «авто» вниз — к ручному максимуму.
                    if delta < 0 {
                        self.auto_render_scale = false;
                        self.render_scale = max;
                    }
                } else if delta > 0 && self.render_scale >= max {
                    self.auto_render_scale = true;
                } else {
                    self.render_scale += delta * Self::RENDER_SCALE_STEP;
                }
            }
        }
        self.clamp();
    }

    /// Приводит значения к допустимым диапазонам (файл можно править руками).
    pub fn clamp(&mut self) {
        let (min, max) = Self::VIEW_DISTANCE_RANGE;
        self.view_distance = self.view_distance.clamp(min, max);
        let (min, max) = Self::FOV_RANGE;
        self.fov = self.fov.clamp(min, max);
        let (min, max) = Self::SENSITIVITY_RANGE;
        self.sensitivity = self.sensitivity.clamp(min, max);
        // Горизонт из файла — ближайший из списка не меньше него.
        let horizons = Self::LOD_HORIZONS;
        self.lod_horizon = horizons
            .into_iter()
            .find(|&km| km >= self.lod_horizon)
            .unwrap_or(horizons[horizons.len() - 1]);
        let (min, max) = Self::LOD_DETAIL_RANGE;
        self.lod_detail = self.lod_detail.clamp(min, max);
        let (min, max) = Self::LOD_BLEND_RANGE;
        self.lod_blend = self.lod_blend.clamp(min, max);
        let (min, max) = Self::RENDER_SCALE_RANGE;
        self.render_scale = self.render_scale.clamp(min, max);
        self.effects = self.effects.clamp(0, 2);
        if !crate::server::valid_name(&self.player_name) {
            self.player_name = DEFAULT_PLAYER_NAME.to_string();
        }
    }

    /// Доля появляющихся частиц при настройке «Эффекты».
    pub fn particle_density(&self) -> f32 {
        [0.2, 0.5, 1.0][self.effects.clamp(0, 2) as usize]
    }

    /// Качается ли растительность на ветру (на «минимуме» — нет).
    pub fn wind(&self) -> bool {
        self.effects > 0
    }

    /// Что из настроек касается качества кадра — для `Renderer::set_quality`.
    pub fn render_quality(&self) -> RenderQuality {
        RenderQuality {
            ssao: self.ssao,
            volumetric_clouds: self.volumetric_clouds,
            color_grading: self.color_grading,
            antialiasing: self.antialiasing,
            wind: self.wind(),
            render_scale: (!self.auto_render_scale).then(|| self.render_scale as f32 / 100.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_clamps() {
        let settings = Settings {
            view_distance: 20,
            fov: 90,
            sensitivity: 1.5,
            vsync: false,
            lod_horizon: 8,
            lod_detail: 3,
            lod_blend: 0,
            ssao: false,
            volumetric_clouds: false,
            color_grading: false,
            antialiasing: false,
            effects: 1,
            render_scale: 70,
            auto_render_scale: true,
            player_name: "Друг-2".into(),
            server_address: "192.168.1.5:24680".into(),
        };
        assert_eq!(Settings::parse(&settings.serialize()), settings);

        let mut scaled = Settings::parse(
            "render_scale=20
",
        );
        assert_eq!(scaled.render_scale, 50);
        scaled.change(SettingChange::RenderScale(1));
        assert_eq!(scaled.render_quality().render_scale, Some(0.6));
        for _ in 0..4 {
            scaled.change(SettingChange::RenderScale(1));
        }
        assert_eq!(scaled.render_scale, 100);
        assert!(!scaled.auto_render_scale);
        // За 100 % — «авто», шаг вниз из него — снова 100 %.
        scaled.change(SettingChange::RenderScale(1));
        assert!(scaled.auto_render_scale);
        scaled.change(SettingChange::RenderScale(1));
        assert!(scaled.auto_render_scale);
        scaled.change(SettingChange::RenderScale(-1));
        assert!(!scaled.auto_render_scale);
        assert_eq!(scaled.render_scale, 100);

        let wild = Settings::parse("view_distance=999\nfov=1\nunknown=5\nsensitivity=abc\n");
        assert_eq!(wild.view_distance, 32);
        assert_eq!(wild.fov, 50);
        assert_eq!(wild.sensitivity, 1.0);

        let lod = Settings::parse("lod_horizon=3\nlod_detail=9\nlod_blend=-1\n");
        assert_eq!((lod.lod_horizon, lod.lod_detail, lod.lod_blend), (4, 3, 0));
        let mut stepped = lod.clone();
        stepped.change(SettingChange::LodHorizon(1));
        assert_eq!(stepped.lod_horizon, 8);
        stepped.change(SettingChange::LodHorizon(1));
        assert_eq!(stepped.lod_horizon, 8);
        for _ in 0..5 {
            stepped.change(SettingChange::LodHorizon(-1));
        }
        assert_eq!(stepped.lod_horizon, 0);
        assert_eq!(stepped.lod_rings(), None);
        assert_eq!(
            Settings::default().lod_rings(),
            Some(LodRings {
                first: 16,
                horizon: 256
            })
        );
    }
}
