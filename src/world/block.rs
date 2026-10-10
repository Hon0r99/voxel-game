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
}

impl TextureId {
    /// Все текстуры в порядке слоёв.
    pub const ALL: [TextureId; 8] = [
        TextureId::GrassTop,
        TextureId::GrassSide,
        TextureId::Dirt,
        TextureId::Stone,
        TextureId::Sand,
        TextureId::LogTop,
        TextureId::LogSide,
        TextureId::Leaves,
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

    pub fn def(self) -> &'static BlockDef {
        &BLOCKS[self.0 as usize]
    }

    pub fn is_opaque(self) -> bool {
        self.def().opaque
    }
}

/// Описание типа блока.
pub struct BlockDef {
    pub name: &'static str,
    /// Непрозрачный блок полностью закрывает грани соседей.
    pub opaque: bool,
    /// Текстура для каждой стороны (индекс — `Face::index`). `None` — блок не рисуется.
    pub textures: Option<[TextureId; 6]>,
}

impl BlockDef {
    const fn invisible(name: &'static str) -> Self {
        Self {
            name,
            opaque: false,
            textures: None,
        }
    }

    /// Одна текстура на всех сторонах.
    const fn uniform(name: &'static str, texture: TextureId) -> Self {
        Self {
            name,
            opaque: true,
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
            textures: Some([side, side, top, bottom, side, side]),
        }
    }
}

/// Таблица блоков; индекс совпадает с `BlockId`.
static BLOCKS: [BlockDef; 7] = [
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
    // Пока непрозрачная, как листва в режиме «fast graphics».
    BlockDef::uniform("Листва дуба", TextureId::Leaves),
];
