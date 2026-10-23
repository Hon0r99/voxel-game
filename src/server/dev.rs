//! Режим разработчика (`--dev`): команды в чате для постройки шаблонов — выделение,
//! заливка, копирование, отмена, сохранение в `assets/structures`, проверка построек
//! генерации. Команды решает сервер, как и любые действия. Список и правила —
//! docs/structures.md.

use std::path::{Path, PathBuf};

use glam::{IVec2, IVec3, Vec3};

use super::{Server, ServerPlayer, Target};
use crate::{
    net::protocol::ServerMessage,
    streaming::column_of,
    world::{
        MAX_CHUNK_Y, MIN_CHUNK_Y,
        block::BlockId,
        chunk::{CHUNK_SIZE, ChunkPos},
        generation::{BlockAccess, STRUCTURE_KINDS, Siting, build_structure},
        raycast::raycast,
        structure::{MAX_TEMPLATE_SIDE, Rotation, TEMPLATE_EXTENSION, Template},
    },
};

/// Сколько правок помнит `/undo`.
const UNDO_DEPTH: usize = 16;
/// Дальше этого `/pos1`, `/pos2` и `/paste` не целятся.
const AIM_DISTANCE: f32 = 160.0;
/// `/locate` ищет не дальше стольких клеток сетки построек.
const LOCATE_CELLS: i32 = 40;
/// `/regen` — не больше стольких столбцов от игрока.
const MAX_REGEN_RADIUS: i32 = 4;

const HELP: &str = "/pos1 /pos2 [x y z] - углы выделения (блок под прицелом), /desel, \
/fill [блок], /replace <блок> [блок], /copy, /paste, /rotate, /undo, \
/save <имя> [слоёв под землёй], /load <имя>, /list, /tp <x y z>, \
/test <имя> [поворот 0-3], /locate <вид>, /regen [радиус в столбцах], \
/event <mist|aurora|fireflies|meteor> - редкое явление сейчас. \
Блок - номер, air или пусто (блок в руке)";

/// Выделение, буфер и отмена игрока в дев-режиме.
#[derive(Default)]
pub struct DevTools {
    corners: [Option<IVec3>; 2],
    clipboard: Option<Template>,
    /// Прежние блоки клеток каждой правки, последняя — в конце.
    undo: Vec<Vec<(IVec3, BlockId)>>,
}

impl DevTools {
    /// Выделение `(min, max)` включительно, если заданы оба угла.
    pub fn selection(&self) -> Option<(IVec3, IVec3)> {
        let [Some(a), Some(b)] = self.corners else {
            return None;
        };
        Some((a.min(b), a.max(b)))
    }
}

/// Имя шаблона — оно же имя файла.
fn valid_template_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub fn template_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.{TEMPLATE_EXTENSION}"))
}

type Reply = Result<String, String>;

impl Server {
    /// Сообщение чата, начатое с `/`. Ответ — только автору.
    pub(super) fn command(&mut self, player: &mut ServerPlayer, text: &str) {
        let reply = if self.dev {
            let mut words = text.trim_start_matches('/').split_whitespace();
            let name = words.next().unwrap_or_default();
            let args: Vec<&str> = words.collect();
            self.run_command(player, name, &args)
        } else {
            Err("команды - только в режиме разработчика (--dev)".into())
        };
        let text = reply.unwrap_or_else(|err| format!("Ошибка: {err}"));
        self.send(
            Target::Player(player.id),
            ServerMessage::Chat {
                from: String::new(),
                text,
            },
        );
    }

    fn run_command(&mut self, player: &mut ServerPlayer, name: &str, args: &[&str]) -> Reply {
        match name {
            "help" => Ok(HELP.into()),
            "pos1" => self.set_corner(player, 0, args),
            "pos2" => self.set_corner(player, 1, args),
            "desel" => {
                player.dev.corners = [None; 2];
                self.send_selection(player);
                Ok("Выделение снято".into())
            }
            "fill" => {
                let block = self.block_arg(player, args.first().copied())?;
                let (min, max) = selection(player)?;
                let template = filled(min, max, |_| Some(block));
                self.apply(player, &template, min)
            }
            "replace" => {
                let from =
                    self.block_arg(player, Some(args.first().ok_or("какой блок заменить?")?))?;
                let to = self.block_arg(player, args.get(1).copied())?;
                let (min, max) = selection(player)?;
                let template = filled(min, max, |pos| {
                    (self.world.block(pos) == from).then_some(to)
                });
                self.apply(player, &template, min)
            }
            "copy" => {
                let (min, max) = selection(player)?;
                let template = Template::capture(min, max, |pos| self.world.block(pos));
                let size = template.size();
                player.dev.clipboard = Some(template);
                Ok(format!("Скопировано {}×{}×{}", size.x, size.y, size.z))
            }
            "paste" => {
                let template = player
                    .dev
                    .clipboard
                    .clone()
                    .ok_or("буфер пуст: /copy или /load")?;
                let origin = self.aimed_cell(player, true);
                self.apply(player, &template, origin)
            }
            "rotate" => {
                let template = player.dev.clipboard.as_mut().ok_or("буфер пуст")?;
                *template = template.rotated(Rotation(1));
                Ok("Буфер повёрнут на четверть по часовой стрелке".into())
            }
            "undo" => {
                let edit = player.dev.undo.pop().ok_or("отменять нечего")?;
                for &(pos, block) in edit.iter().rev() {
                    self.containers.remove(pos);
                    self.world.set_block(pos, block);
                }
                Ok(format!("Отменено: {} блоков", edit.len()))
            }
            "save" => {
                let name = template_name(args)?;
                let (min, max) = selection(player)?;
                let mut template = Template::capture(min, max, |pos| self.world.block(pos));
                if let Some(ground) = args.get(1) {
                    let ground: i32 = ground.parse().map_err(|_| "слоёв под землёй - число")?;
                    template.ground = ground.clamp(0, template.size().y - 1);
                }
                let path = template_path(&self.structures_dir, name);
                std::fs::create_dir_all(&self.structures_dir)
                    .and_then(|()| std::fs::write(&path, template.encode()))
                    .map_err(|err| format!("не записан {}: {err}", path.display()))?;
                let size = template.size();
                player.dev.clipboard = Some(template);
                Ok(format!(
                    "Шаблон {name} ({}×{}×{}) записан в {}",
                    size.x,
                    size.y,
                    size.z,
                    path.display()
                ))
            }
            "load" => {
                let name = template_name(args)?;
                let path = template_path(&self.structures_dir, name);
                let data = std::fs::read(&path)
                    .map_err(|err| format!("не прочитан {}: {err}", path.display()))?;
                let template = Template::decode(&data)?;
                let size = template.size();
                player.dev.clipboard = Some(template);
                Ok(format!(
                    "В буфере {name} ({}×{}×{}), /paste - поставить",
                    size.x, size.y, size.z
                ))
            }
            "list" => {
                let mut names: Vec<String> = std::fs::read_dir(&self.structures_dir)
                    .map_err(|err| {
                        format!("нет каталога {}: {err}", self.structures_dir.display())
                    })?
                    .filter_map(|entry| {
                        let path = entry.ok()?.path();
                        (path.extension()? == TEMPLATE_EXTENSION)
                            .then(|| path.file_stem()?.to_str().map(String::from))?
                    })
                    .collect();
                names.sort();
                Ok(if names.is_empty() {
                    "Шаблонов нет".into()
                } else {
                    format!("Шаблоны: {}", names.join(", "))
                })
            }
            "test" => {
                let name = template_name(args)?;
                let rotation = match args.get(1) {
                    Some(value) => Rotation(value.parse().map_err(|_| "поворот - 0..3")?),
                    None => Rotation::default(),
                };
                self.test_structure(player, name, rotation)
            }
            "locate" => {
                let name = *args.first().ok_or("какую постройку искать?")?;
                let kind = STRUCTURE_KINDS
                    .iter()
                    .position(|kind| kind.name == name)
                    .ok_or_else(|| {
                        let names: Vec<&str> =
                            STRUCTURE_KINDS.iter().map(|kind| kind.name).collect();
                        format!("нет вида {name}; есть: {}", names.join(", "))
                    })?;
                let near = player.position.floor().as_ivec3();
                let placement = self
                    .generator
                    .locate_structure(name, near, LOCATE_CELLS)
                    .ok_or("рядом не найдено")?;
                let template = self.generator.structure_template(kind, placement.rotation);
                let size = template.size();
                let center =
                    placement.origin + IVec3::new(size.x / 2, template.ground + 1, size.z / 2);
                let distance = (center - near).as_vec3().length() as i32;
                Ok(format!(
                    "{name}: {} {} {} ({distance} блоков), /tp {} {} {}",
                    center.x,
                    center.y,
                    center.z,
                    center.x,
                    center.y + size.y,
                    center.z
                ))
            }
            "regen" => {
                let radius: i32 = match args.first() {
                    Some(value) => value.parse().map_err(|_| "радиус - число столбцов")?,
                    None => 0,
                };
                self.regenerate(player, radius.clamp(0, MAX_REGEN_RADIUS))
            }
            "tp" => {
                let target = coordinates(args)?.ok_or("куда? /tp x y z")?;
                self.teleport(player, target.as_vec3() + Vec3::new(0.5, 0.0, 0.5));
                Ok(format!("Перенос в {} {} {}", target.x, target.y, target.z))
            }
            "event" => {
                use crate::simulation::phenomena::Phenomenon;
                let names = || {
                    Phenomenon::ALL
                        .iter()
                        .map(|kind| kind.key())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let key = args.first().ok_or_else(|| format!("какое? {}", names()))?;
                let kind = Phenomenon::ALL
                    .into_iter()
                    .find(|kind| kind.key() == *key)
                    .ok_or_else(|| format!("нет явления {key}: {}", names()))?;
                self.weather.phenomena.order(kind, self.clock.seconds);
                Ok(format!("Явление {key}"))
            }
            "" => Err("пустая команда, /help - список".into()),
            other => Err(format!("нет команды /{other}, /help - список")),
        }
    }

    fn set_corner(&mut self, player: &mut ServerPlayer, corner: usize, args: &[&str]) -> Reply {
        let pos = match coordinates(args)? {
            Some(pos) => pos,
            None => self.aimed_cell(player, false),
        };
        player.dev.corners[corner] = Some(pos);
        self.send_selection(player);
        let size = player
            .dev
            .selection()
            .map(|(min, max)| {
                let size = max - min + IVec3::ONE;
                format!(", выделено {}×{}×{}", size.x, size.y, size.z)
            })
            .unwrap_or_default();
        Ok(format!(
            "Угол {}: {} {} {}{size}",
            corner + 1,
            pos.x,
            pos.y,
            pos.z
        ))
    }

    pub(super) fn send_selection(&mut self, player: &ServerPlayer) {
        self.send(
            Target::Player(player.id),
            ServerMessage::Selection(player.dev.selection()),
        );
    }

    /// Блок под прицелом игрока (`beside` — клетка перед его гранью); ни во что не попал —
    /// клетка у ног.
    fn aimed_cell(&self, player: &ServerPlayer, beside: bool) -> IVec3 {
        let (sin_yaw, cos_yaw) = player.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = player.pitch.sin_cos();
        let forward = Vec3::new(cos_pitch * sin_yaw, sin_pitch, -cos_pitch * cos_yaw);
        match raycast(&self.world, player.eye(), forward, AIM_DISTANCE) {
            Some(hit) if beside => hit.block + hit.normal,
            Some(hit) => hit.block,
            None => player.position.floor().as_ivec3(),
        }
    }

    /// Блок из аргумента: номер, `air` или (без аргумента) блок предмета в руке.
    fn block_arg(&self, player: &ServerPlayer, arg: Option<&str>) -> Result<BlockId, String> {
        match arg {
            Some("air") => Ok(BlockId::AIR),
            Some(raw) => raw
                .parse()
                .ok()
                .and_then(BlockId::from_raw)
                .ok_or_else(|| format!("нет блока {raw}")),
            None => player
                .gameplay
                .inventory
                .selected_stack()
                .and_then(|stack| stack.item.block())
                .ok_or_else(|| "в руке не блок - укажите номер блока или air".into()),
        }
    }

    /// Ставит клетки шаблона с углом `origin`, запоминая прежние блоки для `/undo`.
    /// Клетки в незагруженных столбцах пропускаются.
    fn apply(&mut self, player: &mut ServerPlayer, template: &Template, origin: IVec3) -> Reply {
        let mut edit = Edit::new(self);
        for (pos, block) in template.blocks() {
            edit.set(origin + pos, block);
        }
        edit.finish(player)
    }

    /// `/test`: шаблон с диска (или вид генерации) ставится в блок под прицелом так же, как
    /// его ставит генератор, — со срезом рельефа и фундаментом.
    fn test_structure(
        &mut self,
        player: &mut ServerPlayer,
        name: &str,
        rotation: Rotation,
    ) -> Reply {
        let kind = STRUCTURE_KINDS.iter().position(|kind| kind.name == name);
        let path = template_path(&self.structures_dir, name);
        let template = match (std::fs::read(&path), kind) {
            (Ok(data), _) => Template::decode(&data)?,
            (Err(_), Some(kind)) => self.generator.structure_template(kind, Rotation(0)).clone(),
            (Err(err), None) => return Err(format!("не прочитан {}: {err}", path.display())),
        };
        let template = template.rotated(rotation);
        let (siting, foundation) = kind.map_or((Siting::Surface { max_drop: 0 }, None), |kind| {
            (
                STRUCTURE_KINDS[kind].siting,
                STRUCTURE_KINDS[kind].foundation,
            )
        });
        let ground = self.aimed_cell(player, false);
        let origin = match siting {
            Siting::Surface { .. } => ground - IVec3::Y * template.ground,
            Siting::Underground { .. } => ground + IVec3::Y,
        };
        let size = template.size();
        let columns = (
            IVec2::new(origin.x, origin.z),
            IVec2::new(origin.x + size.x, origin.z + size.z),
        );
        let mut edit = Edit::new(self);
        build_structure(&template, siting, foundation, origin, columns, &mut edit);
        edit.finish(player)
    }

    /// `/regen`: столбцы вокруг игрока снова такие, как их генерирует генератор сервера
    /// (с шаблонами, прочитанными при открытии мира). Без отмены.
    fn regenerate(&mut self, player: &ServerPlayer, radius: i32) -> Reply {
        let center = column_of(ChunkPos::split(player.position.floor().as_ivec3()).0);
        let mut changed = 0;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let column = center + IVec2::new(dx, dz);
                if !self.streamer.is_loaded(column) {
                    continue;
                }
                let generated: std::collections::HashMap<ChunkPos, _> = self
                    .generator
                    .generate_column(column.x, column.y)
                    .into_iter()
                    .collect();
                for cy in MIN_CHUNK_Y..MAX_CHUNK_Y {
                    let pos = ChunkPos(IVec3::new(column.x, cy, column.y));
                    let chunk = generated.get(&pos);
                    let origin = pos.origin();
                    for index in 0..(CHUNK_SIZE * CHUNK_SIZE * CHUNK_SIZE) as i32 {
                        let size = CHUNK_SIZE as i32;
                        let local =
                            IVec3::new(index % size, index / (size * size), index / size % size);
                        let block = chunk.map_or(BlockId::AIR, |chunk| chunk.get_local(local));
                        let cell = origin + local;
                        if self.world.block(cell) != block {
                            self.containers.remove(cell);
                            self.world.set_block(cell, block);
                            changed += 1;
                        }
                    }
                }
            }
        }
        Ok(format!(
            "Столбцы перегенерированы, изменено {changed} блоков"
        ))
    }
}

/// Правка мира командой: пишет блоки только в загруженные столбцы и запоминает прежние
/// для `/undo`.
struct Edit<'a> {
    server: &'a mut Server,
    old: Vec<(IVec3, BlockId)>,
    skipped: usize,
}

impl<'a> Edit<'a> {
    fn new(server: &'a mut Server) -> Self {
        Self {
            server,
            old: Vec::new(),
            skipped: 0,
        }
    }

    fn finish(self, player: &mut ServerPlayer) -> Reply {
        let changed = self.old.len();
        if !self.old.is_empty() {
            player.dev.undo.push(self.old);
            if player.dev.undo.len() > UNDO_DEPTH {
                player.dev.undo.remove(0);
            }
        }
        Ok(if self.skipped > 0 {
            format!(
                "Изменено {changed} блоков, {} вне загруженного мира",
                self.skipped
            )
        } else {
            format!("Изменено {changed} блоков")
        })
    }
}

impl BlockAccess for Edit<'_> {
    fn get(&self, pos: IVec3) -> Option<BlockId> {
        self.server
            .loaded(pos)
            .then(|| self.server.world.block(pos))
    }

    fn set(&mut self, pos: IVec3, block: BlockId) {
        if !self.server.loaded(pos) {
            self.skipped += 1;
            return;
        }
        let old = self.server.world.block(pos);
        if old != block {
            self.old.push((pos, old));
            self.server.containers.remove(pos);
            self.server.world.set_block(pos, block);
        }
    }
}

fn selection(player: &ServerPlayer) -> Result<(IVec3, IVec3), String> {
    let (min, max) = player
        .dev
        .selection()
        .ok_or("нет выделения: /pos1 и /pos2")?;
    let size = max - min + IVec3::ONE;
    if size.cmpgt(IVec3::splat(MAX_TEMPLATE_SIDE)).any() {
        return Err(format!(
            "выделение {}×{}×{} больше {MAX_TEMPLATE_SIDE} по стороне",
            size.x, size.y, size.z
        ));
    }
    Ok((min, max))
}

/// Шаблон на выделение: клетка — что вернёт `cell` для клетки мира.
fn filled(min: IVec3, max: IVec3, cell: impl Fn(IVec3) -> Option<BlockId>) -> Template {
    let mut template = Template::new(max - min + IVec3::ONE);
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let pos = IVec3::new(x, y, z);
                template.set(pos - min, cell(pos));
            }
        }
    }
    template
}

fn template_name<'a>(args: &[&'a str]) -> Result<&'a str, String> {
    let name = *args.first().ok_or("нужно имя шаблона")?;
    if valid_template_name(name) {
        Ok(name)
    } else {
        Err("имя шаблона - латиница в нижнем регистре, цифры, _ и -".into())
    }
}

/// Три целых координаты; нет аргументов — `None`.
fn coordinates(args: &[&str]) -> Result<Option<IVec3>, String> {
    match args {
        [] => Ok(None),
        [x, y, z] => {
            let parse = |value: &str| {
                value
                    .parse::<i32>()
                    .map_err(|_| format!("не число: {value}"))
            };
            Ok(Some(IVec3::new(parse(x)?, parse(y)?, parse(z)?)))
        }
        _ => Err("координаты - три целых числа".into()),
    }
}
