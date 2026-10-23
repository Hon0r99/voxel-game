//! Звук как событие игры: что прозвучало и обо что. Сервер присылает его клиенту
//! (`Event::Sound`, `Event::SoundAt`), клиент играет и свои звуки интерфейса. Как он звучит —
//! файлы и синтез — решает `audio.rs`, которого сервер не касается.

use crate::world::block::Material;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sound {
    Step(Material),
    Break(Material),
    Place(Material),
    /// Удар по блоку во время добычи.
    Hit(Material),
    Splash,
    Pickup,
    /// Удар по мобу или по игроку.
    Hurt,
    /// Сильный удар: урон от падения.
    HurtHeavy,
    /// Прыжок и приземление звучат шагом по материалу под ногами, приземление — громче.
    Jump(Material),
    Land(Material),
    /// Предмет выброшен.
    Throw,
    Eat,
    /// Кнопка интерфейса.
    Click,
    InventoryOpen,
    InventoryClose,
    /// Выбор слота панели быстрого доступа.
    SlotSwitch,
    /// Инструмент сломался от износа.
    ToolBreak,
}
