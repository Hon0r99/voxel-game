//! Сеть: сообщения клиента и сервера и подключения между ними. Подключение внутри процесса
//! (одиночная игра) — пара каналов без сериализации, по сети — TCP (`tcp.rs`).

pub mod protocol;
pub mod snapshots;
pub mod tcp;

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
    outgoing: Outgoing,
    incoming: Receiver<ServerMessage>,
}

enum Outgoing {
    /// Сервер в этом процессе: сообщения прямо в его канал.
    Local {
        id: ConnectionId,
        server: Sender<ServerInput>,
    },
    /// Поток записи в сокет (`tcp::connect`).
    Remote(Sender<ClientMessage>),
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
            outgoing: Outgoing::Local { id, server },
            incoming,
        }
    }

    /// Подключение через потоки сокета.
    fn remote(outgoing: Sender<ClientMessage>, incoming: Receiver<ServerMessage>) -> Self {
        Self {
            outgoing: Outgoing::Remote(outgoing),
            incoming,
        }
    }

    pub fn send(&self, message: ClientMessage) {
        // Закрытое подключение обнаружится при приёме.
        let _ = match &self.outgoing {
            Outgoing::Local { id, server } => server
                .send(ServerInput::Message { id: *id, message })
                .map_err(drop),
            Outgoing::Remote(sender) => sender.send(message).map_err(drop),
        };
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
    /// Сокет закрывает поток записи, когда канал к нему закрывается.
    fn drop(&mut self) {
        if let Outgoing::Local { id, server } = &self.outgoing {
            let _ = server.send(ServerInput::Disconnected { id: *id });
        }
    }
}
