//! Подключения по TCP: на каждое — поток чтения и поток записи, сообщения — кадры
//! `postcard` с длиной впереди (`protocol::encode_frame`). Сервер получает всё через тот же
//! канал `ServerInput`, что и локальные подключения.

use std::{
    io::{self, BufReader, BufWriter, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::JoinHandle,
    time::Duration,
};

use serde::{Serialize, de::DeserializeOwned};

use super::{
    ClientLink, ServerInput, next_connection_id,
    protocol::{ClientMessage, MAX_FRAME_BYTES, ServerMessage, decode, encode_frame},
};

/// Порт сервера по умолчанию.
pub const DEFAULT_PORT: u16 = 24680;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Как часто поток приёма подключений проверяет, не пора ли остановиться.
const ACCEPT_POLL: Duration = Duration::from_millis(100);

/// Приём подключений к серверу; останавливается при drop (уже принятые живут дальше).
pub struct Listener {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// Слушать `address` (например `0.0.0.0:24680`), подключения — в `server`.
    pub fn bind(address: impl ToSocketAddrs, server: Sender<ServerInput>) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        let address = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("net-accept".into())
            .spawn(move || accept_loop(&listener, &server, &stopped))?;
        tracing::info!(%address, "Сервер принимает подключения");
        Ok(Self {
            address,
            stop,
            thread: Some(thread),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn accept_loop(listener: &TcpListener, server: &Sender<ServerInput>, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                if let Err(err) = serve_connection(stream, server.clone()) {
                    tracing::warn!(%peer, "Не удалось принять подключение: {err}");
                } else {
                    tracing::info!(%peer, "Новое подключение");
                }
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(ACCEPT_POLL);
            }
            Err(err) => {
                tracing::warn!("Ошибка приёма подключения: {err}");
                std::thread::sleep(ACCEPT_POLL);
            }
        }
    }
}

/// Подключение на стороне сервера: чтение — в канал сервера, запись — из канала подключения.
fn serve_connection(stream: TcpStream, server: Sender<ServerInput>) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    let id = next_connection_id();
    let (outgoing, messages) = mpsc::channel::<ServerMessage>();
    let reader = stream.try_clone()?;
    spawn_writer(format!("net-write-{id}"), stream, messages)?;
    // `Connected` — раньше любого сообщения от клиента.
    if server
        .send(ServerInput::Connected { id, outgoing })
        .is_err()
    {
        return Ok(());
    }
    std::thread::Builder::new()
        .name(format!("net-read-{id}"))
        .spawn(move || {
            let mut reader = BufReader::new(reader);
            loop {
                match read_frame::<ClientMessage>(&mut reader) {
                    Ok(message) => {
                        if server.send(ServerInput::Message { id, message }).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        if err.kind() != io::ErrorKind::UnexpectedEof {
                            tracing::debug!(id, "Подключение закрыто: {err}");
                        }
                        break;
                    }
                }
            }
            let _ = server.send(ServerInput::Disconnected { id });
        })?;
    Ok(())
}

/// Поток записи: сообщения из канала — в сокет; канал закрыт — сокет закрывается.
fn spawn_writer<T: Serialize + Send + 'static>(
    name: String,
    stream: TcpStream,
    messages: Receiver<T>,
) -> io::Result<()> {
    std::thread::Builder::new().name(name).spawn(move || {
        let mut writer = BufWriter::new(&stream);
        'write: while let Ok(message) = messages.recv() {
            if writer.write_all(&encode_frame(&message)).is_err() {
                break;
            }
            // Всё, что уже в очереди, — одной отправкой.
            while let Ok(message) = messages.try_recv() {
                if writer.write_all(&encode_frame(&message)).is_err() {
                    break 'write;
                }
            }
            if writer.flush().is_err() {
                break;
            }
        }
        drop(writer);
        let _ = stream.shutdown(Shutdown::Both);
    })?;
    Ok(())
}

fn read_frame<T: DeserializeOwned>(reader: &mut impl Read) -> io::Result<T> {
    let mut length = [0u8; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("слишком большое сообщение: {length} байт"),
        ));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    decode(&body).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Подключиться к серверу по адресу `host` или `host:port` (без порта — `DEFAULT_PORT`).
pub fn connect(address: &str) -> io::Result<ClientLink> {
    let address = address.trim();
    let with_port = if address.contains(':') && !address.ends_with(']') {
        address.to_string()
    } else {
        format!("{address}:{DEFAULT_PORT}")
    };
    let target = with_port.to_socket_addrs()?.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("адрес {address} не найден"),
        )
    })?;
    let stream = TcpStream::connect_timeout(&target, CONNECT_TIMEOUT)?;
    stream.set_nodelay(true)?;
    let (outgoing, messages) = mpsc::channel::<ClientMessage>();
    let (incoming_sender, incoming) = mpsc::channel::<ServerMessage>();
    let reader = stream.try_clone()?;
    spawn_writer("net-write".into(), stream, messages)?;
    std::thread::Builder::new()
        .name("net-read".into())
        .spawn(move || {
            let mut reader = BufReader::new(reader);
            while let Ok(message) = read_frame::<ServerMessage>(&mut reader) {
                if incoming_sender.send(message).is_err() {
                    break;
                }
            }
        })?;
    Ok(ClientLink::remote(outgoing, incoming))
}

/// Адрес этого компьютера в локальной сети — его сообщить друзьям. UDP-«подключение» к
/// внешнему адресу ничего не отправляет: система только выбирает, через какой интерфейс
/// пошли бы пакеты.
pub fn local_address() -> Option<std::net::IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::protocol::{PROTOCOL_VERSION, PlayerMove};

    #[test]
    fn messages_cross_a_real_socket() {
        let (server, input) = mpsc::channel();
        let listener = Listener::bind("127.0.0.1:0", server).unwrap();
        let link = connect(&listener.address().to_string()).unwrap();
        link.send(ClientMessage::Hello {
            protocol: PROTOCOL_VERSION,
            name: "Гость".into(),
        });
        link.send(ClientMessage::Move(PlayerMove::default()));

        let ServerInput::Connected { id, outgoing } =
            input.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("первым приходит подключение");
        };
        let ServerInput::Message { message, .. } =
            input.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("затем сообщение");
        };
        assert!(matches!(message, ClientMessage::Hello { name, .. } if name == "Гость"));
        assert!(matches!(
            input.recv_timeout(Duration::from_secs(5)).unwrap(),
            ServerInput::Message { id: same, message: ClientMessage::Move(_) } if same == id
        ));

        outgoing
            .send(ServerMessage::Chat {
                from: "сервер".into(),
                text: "привет".into(),
            })
            .unwrap();
        let reply = link.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(reply, Some(ServerMessage::Chat { text, .. }) if text == "привет"));

        // Клиент ушёл — сервер узнаёт об этом.
        drop(link);
        let closed = loop {
            match input.recv_timeout(Duration::from_secs(5)).unwrap() {
                ServerInput::Disconnected { id: gone } => break gone,
                _ => continue,
            }
        };
        assert_eq!(closed, id);
    }

    #[test]
    fn oversized_frames_are_rejected() {
        let frame = ((MAX_FRAME_BYTES + 1) as u32).to_le_bytes();
        let error = read_frame::<ClientMessage>(&mut &frame[..]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
