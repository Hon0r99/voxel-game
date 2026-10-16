//! Режим разработчика (`--dev`): команды в чате для постройки шаблонов — выделение,
//! заливка, копирование, отмена, сохранение в `assets/structures`. Команды решает сервер,
//! как и любые действия. Список и правила — docs/structures.md.

use std::path::{Path, PathBuf};

use glam::{IVec3, Vec3};

use super::{Server, ServerPlayer, Target};
use crate::{
    net::protocol::ServerMessage,
    world::{
        block::BlockId,
        raycast::raycast,
        structure::{MAX_TEMPLATE_SIDE, Rotation, Template},
    },
};

/// Каталог шаблонов относительно рабочего каталога — `cargo run` из корня репозитория
/// пишет прямо в ассеты игры.
pub const STRUCTURES_DIR: &str = "assets/structures";
pub const TEMPLATE_EXTENSION: &str = "vxs";
/// Сколько правок помнит `/undo`.
const UNDO_DEPTH: usize = 16;
/// Дальше этого `/pos1`, `/pos2` и `/paste` не целятся.
const AIM_DISTANCE: f32 = 160.0;

const HELP: &str = "/pos1 /pos2 [x y z] - углы выделения (блок под прицелом), /desel, \
/fill [блок], /replace <блок> [блок], /copy, /paste, /rotate, /undo, \
/save <имя> [слоёв под землёй], /load <имя>, /list, /tp <x y z>. \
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
            "tp" => {
                let target = coordinates(args)?.ok_or("куда? /tp x y z")?;
                self.teleport(player, target.as_vec3() + Vec3::new(0.5, 0.0, 0.5));
                Ok(format!("Перенос в {} {} {}", target.x, target.y, target.z))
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
        let mut edit = Vec::new();
        let mut skipped = 0;
        for (pos, block) in template.blocks() {
            let cell = origin + pos;
            if !self.loaded(cell) {
                skipped += 1;
                continue;
            }
            let old = self.world.block(cell);
            if old != block {
                edit.push((cell, old));
                self.containers.remove(cell);
                self.world.set_block(cell, block);
            }
        }
        let changed = edit.len();
        if !edit.is_empty() {
            player.dev.undo.push(edit);
            if player.dev.undo.len() > UNDO_DEPTH {
                player.dev.undo.remove(0);
            }
        }
        Ok(if skipped > 0 {
            format!("Изменено {changed} блоков, {skipped} вне загруженного мира")
        } else {
            format!("Изменено {changed} блоков")
        })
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
