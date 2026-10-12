//! Сеть: сообщения клиента и сервера и подключения между ними. Подключение внутри процесса
//! (одиночная игра) — пара каналов без сериализации.

// Клиент начнёт пользоваться подключением на этапе MP5 (docs/multiplayer-plan.md).
#![allow(dead_code)]

pub mod protocol;

use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{self, Receiver, Sender, TryRecvError},
};

use protocol::{ClientMessage, ServerMessage};

/// Номер подключения на сервере.
pub type ConnectionId = u64;

static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

pub fn next_connection_id() -> ConnectionId {
    NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed)
}

/// Всё, что приходит в поток сервера: от всех подключений — через один канал.
pub enum ServerInput {
    Connected {
        id: ConnectionId,
        outgoing: Sender<ServerMessage>,
    },
    Message {
        id: ConnectionId,
        message: ClientMessage,
    },
    Disconnected {
        id: ConnectionId,
    },
    /// Сохранить мир и остановиться.
    Shutdown,
}

/// Подключение к серверу со стороны клиента.
pub struct ClientLink {
    id: ConnectionId,
    server: Sender<ServerInput>,
    incoming: Receiver<ServerMessage>,
}

/// Сервер закрыл подключение или остановился.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkClosed;

impl ClientLink {
    /// Подключение к серверу в этом же процессе.
    pub fn local(server: Sender<ServerInput>) -> Self {
        let id = next_connection_id();
        let (outgoing, incoming) = mpsc::channel();
        // Остановленный сервер обнаружится при первом приёме.
        let _ = server.send(ServerInput::Connected { id, outgoing });
        Self {
            id,
            server,
            incoming,
        }
    }

    pub fn send(&self, message: ClientMessage) {
        let _ = self.server.send(ServerInput::Message {
            id: self.id,
            message,
        });
    }

    /// Следующее сообщение сервера, если оно уже пришло.
    pub fn try_recv(&self) -> Result<Option<ServerMessage>, LinkClosed> {
        match self.incoming.try_recv() {
            Ok(message) => Ok(Some(message)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(LinkClosed),
        }
    }

    /// Ждать сообщение не дольше `timeout` (тесты, ожидание приветствия).
    pub fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<Option<ServerMessage>, LinkClosed> {
        match self.incoming.recv_timeout(timeout) {
            Ok(message) => Ok(Some(message)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(LinkClosed),
        }
    }
}

impl Drop for ClientLink {
    fn drop(&mut self) {
        let _ = self.server.send(ServerInput::Disconnected { id: self.id });
    }
}
