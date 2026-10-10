/// Сторона блока. Порядок вариантов задаёт индексы в `BlockDef::textures`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl Face {
    pub const ALL: [Face; 6] = [
        Face::PosX,
        Face::NegX,
        Face::PosY,
        Face::NegY,
        Face::PosZ,
        Face::NegZ,
    ];

    /// Смещение к соседнему блоку, с которым граничит эта сторона.
    pub const fn normal(self) -> [i32; 3] {
        match self {
            Face::PosX => [1, 0, 0],
            Face::NegX => [-1, 0, 0],
            Face::PosY => [0, 1, 0],
            Face::NegY => [0, -1, 0],
            Face::PosZ => [0, 0, 1],
            Face::NegZ => [0, 0, -1],
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    /// Ось нормали: 0 — X, 1 — Y, 2 — Z.
    pub const fn axis(self) -> usize {
        match self {
            Face::PosX | Face::NegX => 0,
            Face::PosY | Face::NegY => 1,
            Face::PosZ | Face::NegZ => 2,
        }
    }
}

/// Текстура блока. Значение варианта — номер слоя в GPU texture array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TextureId {
    GrassTop,
    GrassSide,
    Dirt,
    Stone,
    Sand,
    LogTop,
    LogSide,
    Leaves,
    Gravel,
    Snow,
    Water,
}

impl TextureId {
    /// Все текстуры в порядке слоёв.
    pub const ALL: [TextureId; 11] = [
        TextureId::GrassTop,
        TextureId::GrassSide,
        TextureId::Dirt,
        TextureId::Stone,
        TextureId::Sand,
        TextureId::LogTop,
        TextureId::LogSide,
        TextureId::Leaves,
        TextureId::Gravel,
        TextureId::Snow,
        TextureId::Water,
    ];

    pub const fn layer(self) -> u32 {
        self as u32
    }
}

/// Компактный ID типа блока. Свойства блока берутся из общей таблицы, а не хранятся в каждом блоке.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct BlockId(pub u16);

impl BlockId {
    pub const AIR: Self = Self(0);
    pub const STONE: Self = Self(1);
    pub const DIRT: Self = Self(2);
    pub const GRASS: Self = Self(3);
    pub const SAND: Self = Self(4);
    pub const OAK_LOG: Self = Self(5);
    pub const OAK_LEAVES: Self = Self(6);
    pub const GRAVEL: Self = Self(7);
    pub const SNOW: Self = Self(8);
    pub const WATER: Self = Self(9);

    /// ID из сохранённых данных; `None`, если такого блока нет.
    pub fn from_raw(raw: u16) -> Option<Self> {
        ((raw as usize) < BLOCKS.len()).then_some(Self(raw))
    }

    pub fn def(self) -> &'static BlockDef {
        &BLOCKS[self.0 as usize]
    }

    pub fn is_opaque(self) -> bool {
        self.def().opaque
    }

    pub fn is_solid(self) -> bool {
        self.def().solid
    }
}

/// В каком проходе рисуется блок.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderLayer {
    Opaque,
    /// Со смешиванием по альфе, после всех непрозрачных и от дальних чанков к ближним.
    Translucent,
}

/// Описание типа блока.
pub struct BlockDef {
    pub name: &'static str,
    /// Непрозрачный блок полностью закрывает грани соседей.
    pub opaque: bool,
    /// Твёрдый блок останавливает игрока.
    pub solid: bool,
    /// Можно ли навести на блок прицел (жидкости и воздух пропускаются).
    pub targetable: bool,
    /// Насколько блок ослабляет небесный свет сверх обычной потери 1 за шаг:
    /// 0 — воздух, `MAX_LIGHT` и больше — свет не проходит.
    pub light_filter: u8,
    pub layer: RenderLayer,
    /// Текстура для каждой стороны (индекс — `Face::index`). `None` — блок не рисуется.
    pub textures: Option<[TextureId; 6]>,
}

impl BlockDef {
    const fn invisible(name: &'static str) -> Self {
        Self {
            name,
            opaque: false,
            solid: false,
            targetable: false,
            light_filter: 0,
            layer: RenderLayer::Opaque,
            textures: None,
        }
    }

    /// Одна текстура на всех сторонах.
    const fn uniform(name: &'static str, texture: TextureId) -> Self {
        Self {
            name,
            opaque: true,
            solid: true,
            targetable: true,
            light_filter: 15,
            layer: RenderLayer::Opaque,
            textures: Some([texture; 6]),
        }
    }

    /// Разные текстуры для верха, боков и низа.
    const fn column(
        name: &'static str,
        top: TextureId,
        side: TextureId,
        bottom: TextureId,
    ) -> Self {
        Self {
            name,
            opaque: true,
            solid: true,
            targetable: true,
            light_filter: 15,
            layer: RenderLayer::Opaque,
            textures: Some([side, side, top, bottom, side, side]),
        }
    }

    /// Листва: рисуется как непрозрачный блок («fast graphics»), но пропускает небесный свет,
    /// ослабляя его, — под кронами полумрак, а не полная тень.
    const fn foliage(name: &'static str, texture: TextureId) -> Self {
        let mut def = Self::uniform(name, texture);
        def.light_filter = 1;
        def
    }

    /// Полупрозрачная жидкость: не закрывает соседей и не ловит прицел.
    const fn liquid(name: &'static str, texture: TextureId) -> Self {
        Self {
            name,
            opaque: false,
            solid: false,
            targetable: false,
            light_filter: 1,
            layer: RenderLayer::Translucent,
            textures: Some([texture; 6]),
        }
    }
}

/// Таблица блоков; индекс совпадает с `BlockId`.
static BLOCKS: [BlockDef; 10] = [
    BlockDef::invisible("Воздух"),
    BlockDef::uniform("Камень", TextureId::Stone),
    BlockDef::uniform("Земля", TextureId::Dirt),
    BlockDef::column(
        "Трава",
        TextureId::GrassTop,
        TextureId::GrassSide,
        TextureId::Dirt,
    ),
    BlockDef::uniform("Песок", TextureId::Sand),
    BlockDef::column(
        "Бревно дуба",
        TextureId::LogTop,
        TextureId::LogSide,
        TextureId::LogTop,
    ),
    BlockDef::foliage("Листва дуба", TextureId::Leaves),
    BlockDef::uniform("Гравий", TextureId::Gravel),
    BlockDef::uniform("Снег", TextureId::Snow),
    BlockDef::liquid("Вода", TextureId::Water),
];
