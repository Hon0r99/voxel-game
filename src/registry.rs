//! Ключи блоков и предметов — устойчивые имена для сохранений и файлов шаблонов.
//!
//! Числовой ID (`BlockId`, `ItemId`) — индекс в таблице и может меняться: блоки и предметы
//! можно вставлять, переставлять и удалять. На диск идёт ключ: имя константы строчными
//! буквами (`BlockId::OAK_LOG` → `oak_log`), у состояний семейства — ключ основы со
//! свойствами (`door[facing=2,open=1,upper=0]`), у предметов без константы — по виду
//! (`iron_pickaxe`). Поэтому константы `BlockId` и `ItemId` не переименовываются: старые
//! миры перестанут их узнавать.

use std::collections::HashMap;

/// Объявляет константы ID и таблицу их имён `$names` — основу ключей.
macro_rules! named_ids {
    (
        $(#[$impl_meta:meta])* $ty:ident, $names:ident {
            $($(#[$meta:meta])* $name:ident = $id:literal,)*
        }
    ) => {
        $(#[$impl_meta])*
        impl $ty {
            $($(#[$meta])* pub const $name: Self = Self($id);)*
        }

        /// Константы и их имена — ключи в сохранениях (`crate::registry`).
        const $names: &[($ty, &str)] = &[$(($ty($id), stringify!($name)),)*];
    };
}

pub(crate) use named_ids;

/// Ключи всех ID таблицы по порядку и обратный поиск.
pub struct Keys {
    names: Vec<String>,
    index: HashMap<String, u16>,
}

impl Keys {
    /// Ключи по ID; повтор ключа — ошибка в таблице (её ловят тесты).
    pub fn new(names: Vec<String>) -> Self {
        let mut index = HashMap::with_capacity(names.len());
        for (id, name) in names.iter().enumerate() {
            assert!(!name.is_empty(), "пустой ключ у ID {id}");
            let previous = index.insert(name.clone(), id as u16);
            assert!(previous.is_none(), "ключ {name} повторяется");
        }
        Self { names, index }
    }

    pub fn name(&self, id: u16) -> &str {
        &self.names[usize::from(id)]
    }

    pub fn id(&self, name: &str) -> Option<u16> {
        self.index.get(name).copied()
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }
}

/// Ключ из имени константы: `OAK_LOG` → `oak_log`.
pub fn constant_key(name: &str) -> String {
    name.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use crate::{
        items::{ArmorSlot, ArmorTier, ItemId, ItemStack, ToolKind, ToolTier},
        world::block::{BlockId, Facing, Open},
    };

    /// У каждого ID свой ключ, и по ключу находится тот же ID (повтор уронил бы `Keys::new`).
    #[test]
    fn every_block_and_item_has_a_unique_key() {
        for block in BlockId::all() {
            assert_eq!(
                BlockId::from_key(block.key()),
                Some(block),
                "{}",
                block.key()
            );
        }
        for item in ItemId::all() {
            assert_eq!(ItemId::from_key(item.key()), Some(item), "{}", item.key());
        }
        assert_eq!(BlockId::from_key("нет такого"), None);
    }

    #[test]
    fn keys_come_from_constants_states_and_kinds() {
        assert_eq!(BlockId::OAK_LOG.key(), "oak_log");
        assert_eq!(BlockId::FURNACE_LIT.key(), "furnace_lit");
        assert_eq!(
            BlockId::trapdoor(Facing::South, true).key(),
            "trapdoor[facing=1,open=1]"
        );
        assert_eq!(
            BlockId::door(true, Facing::North, false).key(),
            "door[facing=0,open=0,upper=1]"
        );
        assert_eq!(ItemId::TORCH.key(), "torch");
        assert_eq!(
            ItemId::tool(ToolKind::Pickaxe, ToolTier::Iron).key(),
            "iron_pickaxe"
        );
        assert_eq!(
            ItemId::armor(ArmorSlot::Head, ArmorTier::Gold).key(),
            "gold_head"
        );
        assert_eq!(
            ItemId::for_block(BlockId::GRANITE).map(ItemId::key),
            Some("granite")
        );
        assert_eq!(BlockId::TRAPDOOR.with(Open(true)).base(), BlockId::TRAPDOOR);
    }

    /// В JSON (сохранения) предмет — ключом, в postcard (сеть) — числом.
    #[test]
    fn item_ids_are_keys_in_json_and_numbers_on_the_wire() {
        let stack = ItemStack::new(ItemId::IRON_INGOT, 3);
        let json = serde_json::to_string(&stack).unwrap();
        assert!(json.contains("\"iron_ingot\""), "{json}");
        assert_eq!(serde_json::from_str::<ItemStack>(&json).unwrap(), stack);
        assert!(serde_json::from_str::<ItemId>("\"нет такого\"").is_err());

        let wire = postcard::to_stdvec(&stack).unwrap();
        assert!(wire.len() <= 6, "{wire:?}");
        assert_eq!(postcard::from_bytes::<ItemStack>(&wire).unwrap(), stack);
    }
}
