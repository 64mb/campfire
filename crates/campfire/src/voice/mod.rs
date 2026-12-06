mod media;
mod relay;

pub use relay::Relay;

use std::io;
use std::net::SocketAddr;

use serde::Serialize;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};

use self::media::MediaServer;

pub const MAX_OFFER_BYTES: usize = 32 * 1024;
const ROOM_CAPACITY: usize = 4;
const SERVER_CAPACITY: usize = 64;
const COMMAND_CAPACITY: usize = 32;

#[derive(Clone)]
pub struct Voice {
    commands: mpsc::Sender<Command>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    pub room_id: i64,
    pub user_id: i64,
    pub session_id: i64,
}

#[derive(Debug, Serialize)]
pub struct Joined {
    pub id: String,
    pub sdp: String,
    pub slot: usize,
}

#[derive(Debug, Serialize)]
pub struct Participant {
    pub user_id: i64,
    pub slot: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("Invalid voice offer")]
    InvalidOffer,
    #[error("The voice room is full")]
    RoomFull,
    #[error("The user is already in this voice room")]
    AlreadyJoined,
    #[error("The voice server is full")]
    AtCapacity,
    #[error("The voice server is unavailable")]
    Unavailable,
}

enum Command {
    Join { identity: Identity, sdp: String, result: oneshot::Sender<Result<Joined, VoiceError>> },
    Leave { identity: Identity, id: String, result: oneshot::Sender<()> },
    EvictRoom { room_id: i64, result: oneshot::Sender<()> },
    IsJoined { identity: Identity, id: String, result: oneshot::Sender<bool> },
    Participants { room_id: i64, result: oneshot::Sender<Vec<Participant>> },
    Identities { result: oneshot::Sender<Vec<Identity>> },
    Revoke { identities: Vec<Identity>, result: oneshot::Sender<()> },
}

impl Voice {
    pub async fn bind(bind: SocketAddr, advertise: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(bind).await?;
        let (commands, receiver) = mpsc::channel(COMMAND_CAPACITY);
        let server = MediaServer::new(socket, advertise)?;
        tokio::spawn(server.run(receiver));
        Ok(Self { commands })
    }

    pub fn is_available(&self) -> bool {
        !self.commands.is_closed()
    }

    pub async fn evict_room(&self, room_id: i64) -> Result<(), VoiceError> {
        self.request(|result| Command::EvictRoom { room_id, result }).await
    }

    pub async fn join(&self, room_id: i64, user_id: i64, session_id: i64, sdp: String) -> Result<Joined, VoiceError> {
        if sdp.len() > MAX_OFFER_BYTES {
            return Err(VoiceError::InvalidOffer);
        }
        let identity = Identity { room_id, user_id, session_id };
        self.request(|result| Command::Join { identity, sdp, result }).await?
    }

    pub async fn leave(&self, room_id: i64, user_id: i64, session_id: i64, id: &str) -> Result<(), VoiceError> {
        let identity = Identity { room_id, user_id, session_id };
        self.request(|result| Command::Leave { identity, id: id.into(), result }).await
    }

    pub async fn is_joined(&self, room_id: i64, user_id: i64, session_id: i64, id: &str) -> Result<bool, VoiceError> {
        let identity = Identity { room_id, user_id, session_id };
        self.request(|result| Command::IsJoined { identity, id: id.into(), result }).await
    }

    pub async fn participants(&self, room_id: i64) -> Result<Vec<Participant>, VoiceError> {
        self.request(|result| Command::Participants { room_id, result }).await
    }

    pub async fn identities(&self) -> Result<Vec<Identity>, VoiceError> {
        self.request(|result| Command::Identities { result }).await
    }

    pub async fn revoke(&self, identities: Vec<Identity>) -> Result<(), VoiceError> {
        self.request(|result| Command::Revoke { identities, result }).await
    }

    async fn request<T>(&self, command: impl FnOnce(oneshot::Sender<T>) -> Command) -> Result<T, VoiceError> {
        let (sender, receiver) = oneshot::channel();
        self.commands.try_send(command(sender)).map_err(|_| VoiceError::Unavailable)?;
        receiver.await.map_err(|_| VoiceError::Unavailable)
    }
}
