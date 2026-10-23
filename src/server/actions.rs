//! Действия игроков на сервере: те же правила, что были у одиночной игры, но для любого
//! игрока и с проверкой, что действие возможно (дальность, загруженный мир, режим).

use glam::{IVec2, IVec3, Vec3};

use super::{Server, ServerPlayer, Target};
use crate::{
    gameplay::{self, BlockUse, GameMode, REACH},
    items::{
        ARMOR_SLOTS, HOTBAR_SLOTS, INVENTORY_SLOTS, InventoryTarget, ItemId, ItemKind, ItemStack,
        ToolKind,
    },
    net::protocol::{Action, Aim, CreativeCommand, Event, ServerMessage},
    simulation::{
        farming,
        sleep::{self, Sleep},
        vitals::Vitals,
        weather::WeatherChange,
    },
    sound::Sound,
    streaming::column_of,
    world::{
        block::{BlockId, BlockShape, Facing, Material},
        chunk::ChunkPos,
        fixtures,
        raycast::raycast_through,
    },
};

/// Запас к `gameplay::REACH` на задержку и округления.
const REACH_SLACK: f32 = 2.0;
/// Дальше этого от глаз открытый сундук или печь закрываются.
pub(super) const CONTAINER_RANGE: f32 = REACH + REACH_SLACK;
/// Набросок карты из сундука разведывает круг такого радиуса вокруг постройки.
const LEAD_RADIUS: f32 = 40.0;

/// Сторона света смещения (x, z; север — −Z) в дательном падеже: «к северо-востоку».
fn direction_name(offset: IVec2) -> &'static str {
    const NAMES: [&str; 8] = [
        "востоку",
        "юго-востоку",
        "югу",
        "юго-западу",
        "западу",
        "северо-западу",
        "северу",
        "северо-востоку",
    ];
    // Сектор по 45° без тригонометрии: сравнение с tg 22.5° ≈ 0.4142.
    let (x, z) = (offset.x as f32, offset.y as f32);
    let (ax, az) = (x.abs(), z.abs());
    let sector = if az <= ax * 0.4142 {
        if x >= 0.0 { 0 } else { 4 }
    } else if ax <= az * 0.4142 {
        if z >= 0.0 { 2 } else { 6 }
    } else {
        match (x >= 0.0, z >= 0.0) {
            (true, true) => 1,
            (false, true) => 3,
            (false, false) => 5,
            (true, false) => 7,
        }
    };
    NAMES[sector]
}

impl Server {
    /// Действие игрока. Возвращает клетки, чьё итоговое состояние нужно клиенту в `Ack`:
    /// те, что он мог изменить у себя заранее.
    pub(super) fn act(&mut self, player: &mut ServerPlayer, action: Action) -> Vec<IVec3> {
        if player.dead && action != Action::Respawn {
            return Vec::new();
        }
        match action {
            Action::Break(pos) => {
                self.break_block(player, pos);
                return vec![pos];
            }
            Action::Use(aim) => {
                self.use_item(player, aim);
                return aim
                    .block
                    .map(|(block, normal)| vec![block, block + normal])
                    .unwrap_or_default();
            }
            Action::AttackMob(id) => self.attack_mob(player, id),
            Action::FeedMob(id) => self.feed_mob(player, id),
            Action::SelectSlot(slot) => {
                if usize::from(slot) < HOTBAR_SLOTS {
                    player.gameplay.inventory.selected = usize::from(slot);
                }
            }
            Action::PickBlock(block) => player.gameplay.pick_block(block),
            Action::InventoryClick { target, button } => {
                let valid = match target {
                    InventoryTarget::Slot(slot) => slot < INVENTORY_SLOTS,
                    InventoryTarget::Palette(_) => player.gameplay.is_creative(),
                    // Сетка крафта — только своего размера и когда не открыт сундук или печь.
                    InventoryTarget::CraftGrid(cell) => {
                        let side = player.gameplay.craft_size;
                        cell < side * side && player.open_container.is_none()
                    }
                    InventoryTarget::CraftOutput => player.open_container.is_none(),
                    InventoryTarget::Armor(index) => index < ARMOR_SLOTS,
                    InventoryTarget::Container(_)
                    | InventoryTarget::Panel
                    | InventoryTarget::Outside => false,
                };
                match (target, player.open_container) {
                    (InventoryTarget::Container(slot), Some(pos)) => {
                        self.containers
                            .click(pos, slot, &mut player.gameplay.cursor_stack, button);
                    }
                    _ if valid => player.gameplay.inventory_click(target, button),
                    _ => {}
                }
            }
            Action::CloseInventory => {
                player.open_container = None;
                player.crafting_table = None;
                for stack in player.gameplay.close_inventory() {
                    self.throw_stack(player, stack, player.look());
                }
            }
            Action::Throw(aim) => self.throw_selected(player, aim),
            Action::Respawn => self.respawn(player),
            Action::LeaveBed => self.wake(player, false),
            Action::AddMark(column) => {
                if self.marks.add_flag(column) {
                    self.send_marks();
                }
            }
            Action::RemoveMark(column) => {
                if self.marks.remove_flag(column) {
                    self.send_marks();
                }
            }
            Action::ToggleMode => {
                player.gameplay.mode = match player.gameplay.mode {
                    GameMode::Survival => GameMode::Creative,
                    GameMode::Creative => {
                        player.flying = false;
                        GameMode::Survival
                    }
                };
                let name = match player.gameplay.mode {
                    GameMode::Survival => "Режим: выживание",
                    GameMode::Creative => "Режим: творческий",
                };
                self.notify(player, name);
            }
            Action::Creative(command) if player.gameplay.is_creative() => {
                self.creative(player, command);
            }
            Action::Creative(_) => {}
        }
        Vec::new()
    }

    /// Содержимое хранилища; сундук постройки при первом открытии получает добычу, а у
    /// развалин и башен — ещё набросок карты: область вокруг соседней постройки
    /// разведана.
    fn open_container(&mut self, player: &ServerPlayer, pos: IVec3, block: BlockId) {
        let fresh = !self.containers.is_looted(pos);
        let generator = &self.generator;
        self.containers
            .open_with_loot(pos, block, || generator.structure_loot(pos));
        if !fresh || !self.containers.is_looted(pos) {
            return;
        }
        let Some(lead) = self.generator.structure_lead(pos) else {
            return;
        };
        let regions = self
            .exploration
            .reveal(lead.x as f32 + 0.5, lead.y as f32 + 0.5, LEAD_RADIUS);
        if !regions.is_empty() {
            self.send(Target::All, ServerMessage::Explored(regions));
        }
        let offset = lead - IVec2::new(pos.x, pos.z);
        let distance = offset.as_vec2().length().round() as i32;
        self.notify(
            player,
            format!(
                "В сундуке набросок карты: отмечено место в {distance} блоках к {} (M — карта)",
                direction_name(offset)
            ),
        );
    }

    fn notify(&mut self, player: &ServerPlayer, text: impl Into<String>) {
        self.event(Target::Player(player.id), Event::Notice(text.into()));
    }

    pub(super) fn loaded(&self, cell: IVec3) -> bool {
        self.streamer.is_loaded(column_of(ChunkPos::split(cell).0))
    }

    /// Клетка в пределах досягаемости игрока и её столбец загружен.
    fn reachable(&self, player: &ServerPlayer, cell: IVec3) -> bool {
        let center = cell.as_vec3() + Vec3::splat(0.5);
        self.loaded(cell) && player.eye().distance(center) <= REACH + REACH_SLACK
    }

    /// Клетку не занимает ни один игрок — туда можно поставить твёрдый блок. Действующий
    /// игрок `actor` на время действия вынут из подключений, его тело проверяется отдельно.
    fn free_of_players(&self, actor: &ServerPlayer, cell: IVec3) -> bool {
        std::iter::once(actor)
            .chain(self.players())
            .all(|player| player.dead || !player.body().intersects_block(cell))
    }

    fn near(position: Vec3, except: Option<u32>) -> Target {
        Target::Near { position, except }
    }

    /// Крошки и звук сломанного блока у игроков рядом (кроме сломавшего: он уже показал).
    pub(super) fn broken_event(&mut self, pos: IVec3, block: BlockId, except: Option<u32>) {
        let center = pos.as_vec3() + Vec3::splat(0.5);
        self.event(
            Self::near(center, except),
            Event::BlockBroken { pos, block },
        );
    }

    pub(super) fn sound_at(&mut self, sound: Sound, position: Vec3, except: Option<u32>) {
        self.event(
            Self::near(position, except),
            Event::SoundAt(sound, position),
        );
    }

    fn break_block(&mut self, player: &mut ServerPlayer, pos: IVec3) {
        let block = self.world.block(pos);
        let held = player
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        // В выживании ломается только добываемое: не бедрок, не вода и не лава.
        let mineable =
            player.gameplay.is_creative() || gameplay::break_time(block, held).is_some();
        if !self.reachable(player, pos) || block == BlockId::AIR || !mineable {
            return;
        }
        // Кровать и дверь ломаются целиком, добыча — одна.
        let other = sleep::bed_at(&self.world, pos)
            .map(|(head, foot, _)| if head == pos { foot } else { head })
            .or_else(|| {
                fixtures::door_at(&self.world, pos).map(|door| {
                    if door.lower == pos {
                        door.upper()
                    } else {
                        door.lower
                    }
                })
            });
        self.world.set_block(pos, BlockId::AIR);
        self.broken_event(pos, block, Some(player.id));
        if let Some(other) = other {
            let other_block = self.world.block(other);
            self.world.set_block(other, BlockId::AIR);
            self.broken_event(other, other_block, None);
        }
        for stack in player.gameplay.on_block_broken(block, pos) {
            self.drop_item(pos.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 3.0);
        }
        // Лестницы на боках и дверь сверху без опоры ломаются с добычей.
        for cell in [Some(pos), other].into_iter().flatten() {
            for attached in fixtures::supported_by(&self.world, cell) {
                self.break_unsupported(player, attached);
            }
        }
        // Растение, пшеница, факел, трава и мелочь без опоры снизу ломаются вместе с ней.
        let above = pos + IVec3::Y;
        let plant = self.world.block(above);
        if plant.def().shape.is_ground_cover() {
            self.world.set_block(above, BlockId::AIR);
            self.broken_event(above, plant, None);
            for stack in player.gameplay.on_block_broken(plant, above) {
                self.drop_item(above.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 2.0);
            }
        }
        // Сундук постройки, который ни разу не открывали, — с добычей.
        self.open_container(player, pos, block);
        for stack in self.containers.remove(pos) {
            self.drop_item(pos.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 3.0);
        }
        self.wear_held(player, gameplay::block_wear(block, held));
    }

    /// Блок, потерявший опору, ломается с добычей; дверь — целиком.
    fn break_unsupported(&mut self, player: &ServerPlayer, cell: IVec3) {
        let block = self.world.block(cell);
        if let Some(door) = fixtures::door_at(&self.world, cell) {
            let upper = door.upper();
            let upper_block = self.world.block(upper);
            self.world.set_block(upper, BlockId::AIR);
            self.broken_event(upper, upper_block, None);
        }
        self.world.set_block(cell, BlockId::AIR);
        self.broken_event(cell, block, None);
        for stack in player.gameplay.on_block_broken(block, cell) {
            self.drop_item(cell.as_vec3() + Vec3::splat(0.5), stack, Vec3::Y * 2.0);
        }
        // Цепь из звеньев и фонарь на ней падают целиком.
        for attached in fixtures::supported_by(&self.world, cell) {
            self.break_unsupported(player, attached);
        }
    }

    /// Износ инструмента в руке; сломанный исчезает со звуком.
    fn wear_held(&mut self, player: &mut ServerPlayer, amount: u16) {
        if player.gameplay.wear_held(amount) {
            self.event(Target::Player(player.id), Event::ToolBroke);
        }
    }

    /// Правая кнопка: дверь, кровать, сундук и печь, верстак, мотыга, семена, броня, еда,
    /// иначе установка блока. Животных кормят отдельным действием (`FeedMob`).
    fn use_item(&mut self, player: &mut ServerPlayer, aim: Aim) {
        let hit = aim
            .block
            .filter(|(block, _)| self.reachable(player, *block));
        let held = player
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        if let Some((pos, _)) = hit
            && let Some(usage) = gameplay::block_use(&self.world, pos, held, player.gameplay.mode)
        {
            self.use_block(player, pos, usage);
            return;
        }
        if held == Some(ItemId::BEDROLL) {
            if let Some((pos, IVec3::Y)) = hit {
                self.use_bedroll(player, pos + IVec3::Y, aim.forward);
            }
            return;
        }
        match (held.map(|item| item.def().kind), hit) {
            (Some(ItemKind::Bucket(contents)), _) => {
                return self.use_bucket(player, hit, aim.forward, contents);
            }
            // Лопата утаптывает тропу из земли и травы (не снизу).
            (Some(ItemKind::Tool(ToolKind::Shovel, _)), Some((pos, normal))) => {
                if normal != IVec3::NEG_Y
                    && let Some(path) = farming::tread_path(&mut self.world, pos)
                {
                    if let Some(grass) = path.cut {
                        self.drop_block_loot(path.soil + IVec3::Y, grass);
                    }
                    self.sound_at(
                        Sound::Place(Material::Earth),
                        path.soil.as_vec3() + Vec3::splat(0.5),
                        None,
                    );
                    self.wear_held(player, 1);
                }
                return;
            }
            // Костная мука: пшеница и черника растут, на траве — цветы.
            (Some(ItemKind::Material), Some((pos, _))) if held == Some(ItemId::BONE_MEAL) => {
                let roll = self.rng.next();
                if farming::fertilize(&mut self.world, pos, roll) {
                    player.gameplay.consume_placed();
                    self.sound_at(
                        Sound::Place(Material::Plant),
                        pos.as_vec3() + Vec3::splat(0.5),
                        None,
                    );
                }
                return;
            }
            // Мотыга вспахивает землю (не снизу), семена сажаются на верх пашни.
            (Some(ItemKind::Tool(ToolKind::Hoe, _)), Some((pos, normal))) => {
                if normal != IVec3::NEG_Y
                    && let Some(tilled) = farming::till(&mut self.world, pos)
                {
                    if let Some(grass) = tilled.cut {
                        self.drop_block_loot(tilled.soil + IVec3::Y, grass);
                    }
                    self.sound_at(
                        Sound::Place(Material::Earth),
                        tilled.soil.as_vec3() + Vec3::splat(0.5),
                        None,
                    );
                    self.wear_held(player, 1);
                }
                return;
            }
            (Some(ItemKind::Seed(crop)), Some((pos, normal))) => {
                if normal == IVec3::Y && farming::plant(&mut self.world, pos, crop) {
                    player.gameplay.consume_placed();
                    self.sound_at(
                        Sound::Place(Material::Plant),
                        pos.as_vec3() + Vec3::splat(0.5),
                        None,
                    );
                }
                return;
            }
            _ => {}
        }
        // Броня надевается; клиент предсказывает это и звучит сам.
        if player.gameplay.equip_selected() {
            self.sound_at(Sound::Pickup, player.eye(), Some(player.id));
            return;
        }
        if let Some(stack) = player.gameplay.inventory.selected_stack()
            && let ItemKind::Food(nourishment) = stack.item.def().kind
        {
            if !player.gameplay.is_creative() && player.vitals.is_hungry() {
                player.gameplay.inventory.take_selected();
                player.vitals.eat(nourishment);
                self.sound_at(Sound::Eat, player.eye(), None);
            }
            return;
        }
        if let Some(hit) = hit {
            self.place_block(player, hit, aim.forward);
        }
    }

    /// Правая кнопка по блоку, который на неё отвечает (`gameplay::block_use`).
    fn use_block(&mut self, player: &mut ServerPlayer, pos: IVec3, usage: BlockUse) {
        let center = pos.as_vec3() + Vec3::splat(0.5);
        match usage {
            BlockUse::Door(door) => {
                fixtures::toggle_door(&mut self.world, door);
                self.sound_at(Sound::Hit(Material::Wood), center, None);
            }
            BlockUse::Trapdoor { facing, open } => {
                self.world.set_block(pos, BlockId::trapdoor(facing, !open));
                self.sound_at(Sound::Hit(Material::Wood), center, None);
            }
            BlockUse::Campfire(toggled) => {
                self.world.set_block(pos, toggled);
                self.sound_at(Sound::Hit(Material::Wood), center, None);
                if toggled == BlockId::CAMPFIRE_OFF {
                    self.wear_held(player, 1);
                }
            }
            BlockUse::Bed { head, facing } => self.use_bed(player, head, facing),
            BlockUse::Container => {
                let block = self.world.block(pos);
                self.open_container(player, pos, block);
                player.open_container = Some(pos);
            }
            BlockUse::PickBerries => {
                self.world.set_block(pos, BlockId::BERRY_BUSH);
                let count = 1 + (self.rng.next() % 2) as u8;
                self.drop_item(center, ItemStack::new(ItemId::BLUEBERRIES, count), Vec3::Y * 2.0);
                self.sound_at(Sound::Hit(Material::Plant), center, None);
            }
            BlockUse::CraftingTable => {
                player.gameplay.open_crafting(3);
                player.crafting_table = Some(pos);
                player.gameplay.workshop = gameplay::workshop_at(&self.world, pos);
                if player.gameplay.workshop {
                    self.notify(
                        player,
                        "Мастерская: два одинаковых изношенных предмета в сетке — ремонт",
                    );
                }
            }
        }
    }

    /// Ведро: пустое черпает первый источник жидкости на луче взгляда (луч — от глаз на
    /// сервере), полное выливает источник у грани блока под прицелом (как установка блока).
    /// В творческом ведро не меняется.
    fn use_bucket(
        &mut self,
        player: &mut ServerPlayer,
        hit: Option<(IVec3, IVec3)>,
        forward: Vec3,
        contents: Option<BlockId>,
    ) {
        let (cell, filled) = match contents {
            None => {
                let Some(found) = raycast_through(&self.world, player.eye(), forward, REACH, true)
                else {
                    return;
                };
                let source = self.world.block(found.block);
                let Some(filled) = ItemId::bucket_of(source.base()) else {
                    return;
                };
                if !source.is_liquid_source() || !self.reachable(player, found.block) {
                    return;
                }
                self.world.set_block(found.block, BlockId::AIR);
                (found.block, filled)
            }
            Some(liquid) => {
                // Ведро воды в воздух — выпить, если хочется пить.
                if hit.is_none() && liquid.is_water() {
                    if !player.gameplay.is_creative() && player.vitals.is_thirsty() {
                        player.vitals.drink();
                        if let Some(rest) = player.gameplay.exchange_selected(ItemId::BUCKET) {
                            self.drop_item(player.eye(), rest, forward * 2.0);
                        }
                        self.sound_at(Sound::Eat, player.eye(), None);
                    }
                    return;
                }
                let Some((pos, normal)) = hit else {
                    return;
                };
                let Some((target, block)) =
                    gameplay::placement(&self.world, pos, normal, liquid, forward)
                else {
                    return;
                };
                if !self.loaded(target) {
                    return;
                }
                self.world.set_block(target, block);
                (target, ItemId::BUCKET)
            }
        };
        if !player.gameplay.is_creative()
            && let Some(rest) = player.gameplay.exchange_selected(filled)
        {
            self.drop_item(player.eye(), rest, forward * 2.0);
        }
        self.sound_at(Sound::Splash, cell.as_vec3() + Vec3::splat(0.5), None);
    }

    /// Кровать — точка возрождения; ночью или в грозу, если рядом нет монстров, — сон.
    fn use_bed(&mut self, player: &mut ServerPlayer, head: IVec3, facing: Facing) {
        if self
            .players()
            .any(|other| other.sleep.is_some_and(|sleep| sleep.head == head))
        {
            self.notify(player, "Кровать занята");
            return;
        }
        let new_spawn = player.bed != Some(head);
        player.bed = Some(head);
        if !self.clock.is_night() && self.weather.thunder() <= 0.0 {
            self.notify(
                player,
                if new_spawn {
                    "Точка возрождения установлена. Спать можно только ночью"
                } else {
                    "Спать можно только ночью или в грозу"
                },
            );
            return;
        }
        let monsters = self
            .mobs
            .list
            .iter()
            .filter(|mob| !mob.kind.is_passive())
            .map(|mob| mob.position);
        if !player.gameplay.is_creative() && sleep::monsters_near(head, monsters) {
            self.notify(player, "Рядом монстры — уснуть не получится");
            return;
        }
        if new_spawn {
            self.notify(player, "Точка возрождения установлена");
        }
        player.sleep = Some(Sleep::new(head, facing));
        self.send(
            Target::Player(player.id),
            ServerMessage::Sleep { head, facing },
        );
    }

    /// Спальник на земле в клетке `cell`: стоянка — возрождение здесь один раз; ночью или в
    /// грозу, если рядом нет монстров, — сон, как в кровати. Спальник остаётся в руке.
    fn use_bedroll(&mut self, player: &mut ServerPlayer, cell: IVec3, forward: Vec3) {
        let free = self.world.block(cell);
        let room = (free == BlockId::AIR || free.def().shape.is_ground_cover())
            && self.world.block(cell + IVec3::Y) == BlockId::AIR
            && self.world.block(cell - IVec3::Y).def().solid;
        if !self.loaded(cell) || !room {
            self.notify(player, "Для спальника нужна ровная свободная земля");
            return;
        }
        let new_camp = player.camp != Some(cell);
        player.camp = Some(cell);
        let night = self.clock.is_night() || self.weather.thunder() > 0.0;
        let monsters = self
            .mobs
            .list
            .iter()
            .filter(|mob| !mob.kind.is_passive())
            .map(|mob| mob.position);
        let calm = player.gameplay.is_creative() || !sleep::monsters_near(cell, monsters);
        if night && calm {
            let facing = Facing::from_direction(forward.x, forward.z);
            player.sleep = Some(Sleep::new(cell, facing));
            self.send(
                Target::Player(player.id),
                ServerMessage::Sleep { head: cell, facing },
            );
        }
        let text = match (new_camp, night, calm) {
            (_, true, false) => "Стоянка отмечена. Рядом монстры — уснуть не получится",
            (true, _, _) => "Стоянка: после гибели — возрождение здесь, один раз",
            (false, false, _) => "Спать можно только ночью или в грозу",
            (false, true, true) => return,
        };
        self.notify(player, text);
    }

    fn place_block(&mut self, player: &mut ServerPlayer, hit: (IVec3, IVec3), forward: Vec3) {
        let (pos, normal) = hit;
        let Some(block) = player.gameplay.block_to_place() else {
            return;
        };
        if normal == IVec3::ZERO {
            return;
        }
        let (wall, cell) = (pos, pos + normal);
        match block.def().shape {
            BlockShape::Bed { .. } => return self.place_bed(player, cell, forward),
            BlockShape::Door { .. } => return self.place_door(player, cell, forward),
            BlockShape::Ladder { .. } => return self.place_ladder(player, wall, cell, block),
            _ => {}
        }
        let Some((target, block)) = gameplay::placement(&self.world, pos, normal, block, forward)
        else {
            return;
        };
        let blocks_player = block.is_solid() && !self.free_of_players(player, target);
        if self.loaded(target) && !blocks_player {
            self.world.set_block(target, block);
            player.gameplay.consume_placed();
            if let Some(material) = block.def().material {
                let center = target.as_vec3() + Vec3::splat(0.5);
                self.sound_at(Sound::Place(material), center, Some(player.id));
            }
        }
    }

    /// Кровать ставится изножьем в `foot`, изголовьем от игрока.
    fn place_bed(&mut self, player: &mut ServerPlayer, foot: IVec3, forward: Vec3) {
        let facing = Facing::from_direction(forward.x, forward.z);
        let head = foot + sleep::step(facing);
        if !self.loaded(foot)
            || !self.loaded(head)
            || !self.free_of_players(player, foot)
            || !self.free_of_players(player, head)
            || !sleep::can_place_bed(&self.world, foot, facing)
        {
            self.notify(
                player,
                "Для кровати нужно два свободных блока на твёрдом полу",
            );
            return;
        }
        sleep::place_bed(&mut self.world, foot, facing);
        player.gameplay.consume_placed();
        if let Some(material) = BlockId::BED.def().material {
            self.sound_at(Sound::Place(material), foot.as_vec3(), None);
        }
    }

    /// Дверь ставится нижней половиной в `lower`, закрытой к игроку.
    fn place_door(&mut self, player: &mut ServerPlayer, lower: IVec3, forward: Vec3) {
        let facing = Facing::from_direction(forward.x, forward.z);
        let upper = lower + IVec3::Y;
        if !self.loaded(lower)
            || !self.loaded(upper)
            || !self.free_of_players(player, lower)
            || !self.free_of_players(player, upper)
            || !fixtures::can_place_door(&self.world, lower)
        {
            self.notify(
                player,
                "Для двери нужно два свободных блока на твёрдом полу",
            );
            return;
        }
        fixtures::place_door(&mut self.world, lower, facing);
        player.gameplay.consume_placed();
        self.sound_at(Sound::Place(Material::Wood), lower.as_vec3(), None);
    }

    /// Лестница или лиана (`block`) ставится на бок стены `wall`, в клетку `cell` перед ним.
    fn place_ladder(&mut self, player: &mut ServerPlayer, wall: IVec3, cell: IVec3, block: BlockId) {
        let placed = fixtures::ladder_for(&self.world, wall, cell, block.base())
            .filter(|_| self.loaded(cell));
        let Some(placed) = placed else {
            let message = if block.base() == BlockId::VINE {
                "Лиану вешают на бок сплошного блока или листвы"
            } else {
                "Лестницу ставят на бок сплошного блока"
            };
            self.notify(player, message);
            return;
        };
        self.world.set_block(cell, placed);
        player.gameplay.consume_placed();
        let material = placed.def().material.unwrap_or(Material::Wood);
        self.sound_at(Sound::Place(material), cell.as_vec3(), None);
    }

    /// Моб с номером `id`, если он в досягаемости игрока.
    fn mob_in_reach(&self, player: &ServerPlayer, id: u32) -> Option<usize> {
        let index = self.mobs.index_of(id)?;
        let mob = &self.mobs.list[index];
        let (min, max) = mob.aabb();
        let closest = player.eye().clamp(min, max);
        (closest.distance(player.eye()) <= REACH + REACH_SLACK).then_some(index)
    }

    fn attack_mob(&mut self, player: &mut ServerPlayer, id: u32) {
        let Some(index) = self.mob_in_reach(player, id) else {
            return;
        };
        let held = player
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item);
        let eye = player.eye();
        let mob = &mut self.mobs.list[index];
        if mob.hurt(gameplay::attack_damage(held), eye) {
            let position = mob.position + Vec3::Y * 0.5;
            self.sound_at(Sound::Hurt, position, None);
            self.wear_held(player, gameplay::attack_wear(held));
        }
    }

    fn feed_mob(&mut self, player: &mut ServerPlayer, id: u32) {
        let Some(index) = self.mob_in_reach(player, id) else {
            return;
        };
        let Some(item) = player
            .gameplay
            .inventory
            .selected_stack()
            .map(|stack| stack.item)
        else {
            return;
        };
        if !self.mobs.feed(index, item) {
            return;
        }
        player.gameplay.consume_placed();
        let mob = &self.mobs.list[index];
        let hearts = mob.position + Vec3::Y * mob.size().1;
        self.sound_at(Sound::Eat, hearts, None);
        self.event(
            Self::near(hearts, None),
            Event::Hearts {
                position: hearts,
                count: 4,
            },
        );
    }

    /// Выбросить предмет из выбранного слота вперёд (инструмент — с его износом).
    fn throw_selected(&mut self, player: &mut ServerPlayer, aim: Aim) {
        let Some(stack) = player.gameplay.inventory.take_selected_one() else {
            return;
        };
        self.throw_stack(player, stack, aim.forward);
    }

    /// Стек вылетает из рук игрока в направлении `forward`.
    pub(super) fn throw_stack(&mut self, player: &ServerPlayer, stack: ItemStack, forward: Vec3) {
        // Глаза — по серверу: клиент мог прислать что угодно.
        let forward = forward.normalize_or_zero();
        let position = player.eye() + forward * 0.5 - Vec3::Y * 0.3;
        self.drop_item(position, stack, forward * 6.0 + Vec3::Y * 1.5);
    }

    fn respawn(&mut self, player: &mut ServerPlayer) {
        if !player.dead {
            return;
        }
        player.vitals = Vitals::default();
        player.dead = false;
        // Стоянка спальника — один раз, потом кровать, потом начало мира.
        let position = match player.camp.take() {
            Some(camp) => camp.as_vec3() + Vec3::new(0.5, 0.0, 0.5),
            None => self.bed_spawn(player).unwrap_or(self.meta.spawn),
        };
        self.teleport(player, position);
    }

    /// Где возродиться у кровати; `None` — кровати нет (сломана), тогда у точки мира.
    /// Пока столбец кровати не загружен, игрок появляется на ней — физика ждёт загрузки.
    fn bed_spawn(&mut self, player: &mut ServerPlayer) -> Option<glam::Vec3> {
        let head = player.bed?;
        if !self.loaded(head) {
            return Some(sleep::bed_top(head));
        }
        match sleep::bed_at(&self.world, head) {
            Some((head, _, facing)) => Some(sleep::bed_exit(&self.world, head, facing)),
            None => {
                player.bed = None;
                self.notify(player, "Кровать не найдена — возрождение в начале мира");
                None
            }
        }
    }

    fn creative(&mut self, player: &mut ServerPlayer, command: CreativeCommand) {
        match command {
            CreativeCommand::NextDayPhase => {
                let phase = self.clock.skip_to_next_phase();
                self.notify(player, phase);
            }
            CreativeCommand::ToggleTimeFrozen => {
                self.time_frozen = !self.time_frozen;
                let text = if self.time_frozen {
                    "Время остановлено"
                } else {
                    "Время идёт"
                };
                self.notify(player, text);
            }
            CreativeCommand::CycleWeather => {
                let sky = self.weather.cycle();
                self.notify(player, format!("Погода: {}", sky.name()));
            }
            CreativeCommand::Weather(change) => match change {
                WeatherChange::Sky(step) => {
                    self.weather.cycle_by(step);
                }
                WeatherChange::Strength(step) => self.weather.adjust_strength(step),
                WeatherChange::Duration(step) => self.weather.adjust_remaining(step),
                WeatherChange::ToggleLock => self.weather.locked = !self.weather.locked,
                WeatherChange::Strike => self.weather.request_strike(),
                // Осадки у игрока выбирает клиент.
                WeatherChange::Precipitation(_) => {}
            },
        }
        let weather = Box::new(self.weather.clone());
        self.send(Target::All, ServerMessage::Weather(weather));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_directions_name_eight_sectors() {
        assert_eq!(direction_name(IVec2::new(100, 3)), "востоку");
        assert_eq!(direction_name(IVec2::new(0, -50)), "северу");
        assert_eq!(direction_name(IVec2::new(40, -40)), "северо-востоку");
        assert_eq!(direction_name(IVec2::new(-30, 28)), "юго-западу");
        assert_eq!(direction_name(IVec2::new(-9, 1)), "западу");
    }
}
