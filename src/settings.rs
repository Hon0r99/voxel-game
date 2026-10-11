//! Пользовательские настройки, общие для всех миров: `settings.cfg` в рабочем каталоге.

use std::{fs, io, path::Path};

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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            view_distance: 12,
            fov: 70,
            sensitivity: 1.0,
            vsync: true,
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
}

impl Settings {
    pub const VIEW_DISTANCE_RANGE: (i32, i32) = (4, 32);
    pub const FOV_RANGE: (i32, i32) = (50, 110);
    pub const SENSITIVITY_RANGE: (f32, f32) = (0.25, 3.0);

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
            "view_distance={}\nfov={}\nsensitivity={}\nvsync={}\n",
            self.view_distance, self.fov, self.sensitivity, self.vsync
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
        };
        assert_eq!(Settings::parse(&settings.serialize()), settings);

        let wild = Settings::parse("view_distance=999\nfov=1\nunknown=5\nsensitivity=abc\n");
        assert_eq!(wild.view_distance, 32);
        assert_eq!(wild.fov, 50);
        assert_eq!(wild.sensitivity, 1.0);
    }
}
