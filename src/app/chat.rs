//! Чат и таблички с именами других игроков.

use super::*;

impl State {
    /// Строка в чат (сообщения, входы и выходы игроков).
    pub(super) fn push_chat(&mut self, text: String) {
        tracing::info!("чат: {text}");
        self.chat.push_back((text, Instant::now()));
        while self.chat.len() > CHAT_HISTORY {
            self.chat.pop_front();
        }
    }

    /// Видимые строки чата: при наборе — последние, иначе — свежие, с затуханием.
    pub(super) fn chat_lines(&self) -> Vec<(String, f32)> {
        if self.screen == Screen::Chat {
            let skip = self.chat.len().saturating_sub(CHAT_OPEN_LINES);
            return self
                .chat
                .iter()
                .skip(skip)
                .map(|(text, _)| (text.clone(), 1.0))
                .collect();
        }
        self.chat
            .iter()
            .filter_map(|(text, at)| {
                let left = CHAT_SHOWN - at.elapsed().as_secs_f32();
                (left > 0.0).then(|| (text.clone(), (left / 2.0).min(1.0)))
            })
            .collect()
    }

    /// Имена других игроков над головами — в пикселях интерфейса.
    pub(super) fn name_tags(&self, size: (f32, f32)) -> Vec<((f32, f32), String)> {
        let view_projection = self.camera.view_projection(size.0 / size.1);
        self.entities
            .players
            .iter()
            .filter(|player| player.position.distance(self.camera.position) < NAME_TAG_RANGE)
            .filter_map(|player| {
                let name = self.others.get(&player.id)?;
                let head = player.position + Vec3::Y * 2.1;
                let clip = view_projection * head.extend(1.0);
                if clip.w <= 0.0 {
                    return None;
                }
                let (x, y) = (clip.x / clip.w, clip.y / clip.w);
                if x.abs() > 1.0 || y.abs() > 1.0 {
                    return None;
                }
                let point = ((x * 0.5 + 0.5) * size.0, (0.5 - y * 0.5) * size.1);
                Some((point, name.clone()))
            })
            .collect()
    }

    /// Клавиша на экране чата: текст, стирание, отправка.
    pub(super) fn chat_key(&mut self, code: KeyCode, text: Option<&str>) {
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let message = self.chat_input.trim().to_string();
                if !message.is_empty() {
                    self.link.send(ClientMessage::Chat(message));
                }
                self.chat_input.clear();
                self.set_screen(Screen::Playing);
            }
            KeyCode::Backspace => {
                self.chat_input.pop();
            }
            _ => {
                for c in text.unwrap_or_default().chars() {
                    if self.chat_input.chars().count() < MAX_CHAT_INPUT
                        && (c == ' ' || (!c.is_control() && has_glyph(c)))
                    {
                        self.chat_input.push(c);
                    }
                }
            }
        }
    }
}
