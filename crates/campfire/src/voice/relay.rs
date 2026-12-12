use std::collections::{HashMap, HashSet};
use std::future::pending;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, ensure};
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::Sha256;
use stun::attributes::{
    ATTR_EVEN_PORT, ATTR_MESSAGE_INTEGRITY, ATTR_MESSAGE_INTEGRITY_SHA256, ATTR_RESERVATION_TOKEN, ATTR_USERNAME, ATTR_XOR_PEER_ADDRESS,
};
use stun::message::{
    Getter, METHOD_ALLOCATE, METHOD_BINDING, METHOD_CHANNEL_BIND, METHOD_CREATE_PERMISSION, METHOD_REFRESH, METHOD_SEND, Message,
    is_message,
};
use tokio::net::UdpSocket;
use tokio::sync::{OwnedSemaphorePermit, RwLock, Semaphore, watch};
use turn::Error as TurnError;
use turn::allocation::AllocationInfo;
use turn::auth::{AuthHandler, generate_auth_key};
use turn::proto::chandata::ChannelData;
use turn::proto::peeraddr::PeerAddress;
use turn::relay::RelayAddressGenerator;
use turn::server::Server;
use turn::server::config::{ConnConfig, ServerConfig};
use uuid::Uuid;
use webrtc_util::Conn;

use super::Identity;

type TurnResult<T> = Result<T, TurnError>;

const TURN_REALM: &str = "Campfire";
const CREDENTIAL_LIFETIME: Duration = Duration::from_secs(8 * 60 * 60);
const ALLOCATION_CAPACITY: usize = 128;
const USER_ALLOCATION_LIMIT: usize = 4;
const MAX_TURN_PACKET: usize = 4096;
const CONTROL_BURST: f64 = 64.0;
const CONTROL_PER_SECOND: f64 = 12.0;

pub struct Relay {
    server: Server,
    admitted: Arc<Mutex<HashMap<SocketAddr, AdmittedControl>>>,
    auth: Arc<RelayAuth>,
    url: String,
}

#[derive(Serialize)]
pub struct TurnCredentials {
    pub urls: String,
    pub username: String,
    pub credential: String,
}

impl Relay {
    pub async fn bind(
        listen: SocketAddr,
        mut advertise: SocketAddr,
        media_bind: SocketAddr,
        media_advertise: SocketAddr,
    ) -> anyhow::Result<Self> {
        ensure!(
            [listen, advertise, media_bind, media_advertise].iter().all(|address| address.is_ipv4() == media_bind.is_ipv4()
                && !matches!(address.ip(), IpAddr::V6(ip) if ip.to_ipv4_mapped().is_some())),
            "TURN and SFU must use the same address family"
        );
        ensure!(
            !advertise.ip().is_unspecified()
                && !advertise.ip().is_multicast()
                && !media_advertise.ip().is_unspecified()
                && !media_advertise.ip().is_multicast(),
            "TURN and SFU advertised addresses must identify a host"
        );
        ensure!(media_bind.port() != 0 && media_advertise.port() != 0, "TURN requires fixed SFU ports");

        let mut media_local = media_bind;
        if media_bind.ip().is_unspecified() {
            let loopback = if media_bind.is_ipv4() { IpAddr::V4(Ipv4Addr::LOCALHOST) } else { IpAddr::V6(Ipv6Addr::LOCALHOST) };
            media_local.set_ip(loopback);
        }
        let socket = UdpSocket::bind(listen).await.context("bind TURN UDP listener")?;
        if advertise.port() == 0 {
            advertise.set_port(socket.local_addr()?.port());
        }
        let auth = Arc::new(RelayAuth { secret: rand::random() });
        let admitted = Arc::new(Mutex::new(HashMap::new()));
        let config = ServerConfig {
            conn_configs: vec![ConnConfig {
                conn: Arc::new(TurnSocket::Listener {
                    socket,
                    peer: media_advertise,
                    budget: Mutex::new(ControlBudget::new()),
                    admitted: admitted.clone(),
                }),
                relay_addr_generator: Box::new(MediaRelay {
                    slots: Arc::new(Semaphore::new(ALLOCATION_CAPACITY)),
                    local: media_local,
                    peer: media_advertise,
                    advertised_ip: advertise.ip(),
                }),
            }],
            realm: TURN_REALM.into(),
            auth_handler: auth.clone(),
            channel_bind_timeout: Duration::from_secs(600),
            alloc_close_notify: None,
        };
        let server = Server::new(config).await.context("start TURN server")?;
        Ok(Self { server, admitted, auth, url: format!("turn:{advertise}?transport=udp") })
    }

    pub fn credentials(&self, room_id: i64, user_id: i64, session_id: i64) -> anyhow::Result<TurnCredentials> {
        let expiry = SystemTime::now().duration_since(UNIX_EPOCH)? + CREDENTIAL_LIFETIME;
        let username = format!("{}:{room_id}:{user_id}:{session_id}:{}", expiry.as_secs(), Uuid::new_v4().simple());
        let credential = self.auth.password(&username);
        Ok(TurnCredentials { urls: self.url.clone(), username, credential })
    }

    pub async fn identities(&self) -> anyhow::Result<Vec<Identity>> {
        Ok(self
            .allocations()
            .await?
            .into_iter()
            .filter_map(|allocation| parse_username(&allocation.username).map(|(_, identity)| identity))
            .collect())
    }

    pub async fn prune(&self, denied: &[Identity]) -> anyhow::Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let mut allocations = self.allocations().await?;
        let previously_admitted: HashSet<_> =
            self.admitted.lock().expect("TURN admitted control lock").values().map(|control| control.username.clone()).collect();
        allocations.sort_unstable_by(|a, b| {
            let priority = |allocation: &AllocationInfo| {
                (!previously_admitted.contains(&allocation.username), parse_username(&allocation.username).map(|(expiry, _)| expiry))
            };
            priority(a).cmp(&priority(b)).then_with(|| a.username.cmp(&b.username))
        });
        let mut counts = HashMap::new();
        let mut rejected = HashSet::new();
        for group in allocations.chunk_by(|a, b| a.username == b.username) {
            let username = group[0].username.as_str();
            let keep = parse_username(username).is_some_and(|(expiry, identity)| {
                if expiry <= now || denied.contains(&identity) {
                    return false;
                }
                let count = counts.entry(identity.user_id).or_insert(0);
                if *count + group.len() > USER_ALLOCATION_LIMIT {
                    return false;
                }
                *count += group.len();
                true
            });
            if !keep {
                rejected.insert(username);
            }
        }
        for username in &rejected {
            self.server.delete_allocations_by_username((*username).to_owned()).await?;
        }
        let admitted: HashMap<_, _> = allocations
            .iter()
            .filter(|allocation| !rejected.contains(allocation.username.as_str()))
            .map(|allocation| (allocation.five_tuple.src_addr, allocation.username.clone()))
            .collect();
        let mut controls = self.admitted.lock().expect("TURN admitted control lock");
        controls.retain(|source, control| admitted.get(source) == Some(&control.username));
        for (source, username) in admitted {
            controls.entry(source).or_insert_with(|| AdmittedControl { username, budget: ControlBudget::new() });
        }
        Ok(())
    }

    async fn allocations(&self) -> anyhow::Result<Vec<AllocationInfo>> {
        Ok(self.server.get_allocations_info(None).await?.into_values().collect())
    }
}

fn parse_username(username: &str) -> Option<(Duration, Identity)> {
    let mut parts = username.split(':');
    let (expiry, room_id, user_id, session_id, nonce) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    Uuid::parse_str(nonce).ok()?;
    Some((
        Duration::from_secs(expiry.parse().ok()?),
        Identity { room_id: room_id.parse().ok()?, user_id: user_id.parse().ok()?, session_id: session_id.parse().ok()? },
    ))
}

struct RelayAuth {
    secret: [u8; 32],
}

impl RelayAuth {
    fn password(&self, username: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.secret).expect("HMAC accepts every key length");
        mac.update(username.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }
}

impl AuthHandler for RelayAuth {
    fn auth_handle(&self, username: &str, realm: &str, _source: SocketAddr) -> TurnResult<Vec<u8>> {
        let expired = || TurnError::Other("invalid or expired voice TURN username".into());
        let (expiry, _) = parse_username(username).ok_or_else(expired)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
        if realm != TURN_REALM || expiry <= now || expiry > now + CREDENTIAL_LIFETIME {
            return Err(expired());
        }
        Ok(generate_auth_key(username, realm, &self.password(username)))
    }
}

struct MediaRelay {
    slots: Arc<Semaphore>,
    local: SocketAddr,
    peer: SocketAddr,
    advertised_ip: IpAddr,
}

#[async_trait]
impl RelayAddressGenerator for MediaRelay {
    fn validate(&self) -> TurnResult<()> {
        Ok(())
    }

    fn supports_family(&self, use_ipv4: bool) -> bool {
        self.peer.is_ipv4() == use_ipv4
    }

    async fn allocate_conn(&self, use_ipv4: bool, requested_port: u16) -> TurnResult<(Arc<dyn Conn + Send + Sync>, SocketAddr)> {
        if !self.supports_family(use_ipv4) || requested_port != 0 {
            return Err(TurnError::ErrRelayAddressInvalid);
        }
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| TurnError::Other("voice TURN capacity reached".into()))?;
        let socket = UdpSocket::bind(SocketAddr::new(self.local.ip(), 0)).await?;
        socket.connect(self.local).await?;
        let address = SocketAddr::new(self.advertised_ip, socket.local_addr()?.port());
        let conn = Arc::new(TurnSocket::Allocation {
            peer: self.peer,
            socket: RwLock::new(Some((socket, slot))),
            closed: watch::Sender::new(false),
        });
        Ok((conn, address))
    }
}

enum TurnSocket {
    Listener {
        socket: UdpSocket,
        peer: SocketAddr,
        budget: Mutex<ControlBudget>,
        admitted: Arc<Mutex<HashMap<SocketAddr, AdmittedControl>>>,
    },
    Allocation {
        peer: SocketAddr,
        socket: RwLock<Option<(UdpSocket, OwnedSemaphorePermit)>>,
        closed: watch::Sender<bool>,
    },
}

struct AdmittedControl {
    username: String,
    budget: ControlBudget,
}

struct ControlBudget {
    tokens: f64,
    last: Instant,
}

impl ControlBudget {
    fn new() -> Self {
        Self { tokens: CONTROL_BURST, last: Instant::now() }
    }

    fn take(&mut self) -> bool {
        let now = Instant::now();
        self.tokens = (self.tokens + (now - self.last).as_secs_f64() * CONTROL_PER_SECOND).min(CONTROL_BURST);
        self.last = now;
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

fn accept_control(
    bytes: &[u8],
    peer: SocketAddr,
    source: SocketAddr,
    budget: &Mutex<ControlBudget>,
    admitted: &Mutex<HashMap<SocketAddr, AdmittedControl>>,
) -> bool {
    if bytes.len() > MAX_TURN_PACKET {
        return false;
    }
    if ChannelData::is_channel_data(bytes) {
        return true;
    }
    if !is_message(bytes) {
        return false;
    }
    let mut message = Message { raw: bytes.to_vec(), ..Default::default() };
    if message.decode().is_err() {
        return false;
    }
    let method = message.typ.method;
    if method != METHOD_SEND {
        let admitted_budget = if matches!(method, METHOD_REFRESH | METHOD_CREATE_PERMISSION | METHOD_CHANNEL_BIND) {
            admitted.lock().expect("TURN admitted control lock").get_mut(&source).map(|control| {
                message.get(ATTR_USERNAME).is_ok_and(|username| username == control.username.as_bytes())
                    && (message.contains(ATTR_MESSAGE_INTEGRITY) || message.contains(ATTR_MESSAGE_INTEGRITY_SHA256))
                    && control.budget.take()
            })
        } else {
            None
        };
        if !admitted_budget.unwrap_or_else(|| budget.lock().expect("TURN budget lock").take()) {
            return false;
        }
    }
    match method {
        METHOD_ALLOCATE => !message.contains(ATTR_EVEN_PORT) && !message.contains(ATTR_RESERVATION_TOKEN),
        METHOD_BINDING | METHOD_REFRESH => true,
        METHOD_CREATE_PERMISSION | METHOD_CHANNEL_BIND | METHOD_SEND => {
            if message.attributes.0.iter().filter(|attr| attr.typ == ATTR_XOR_PEER_ADDRESS).count() != 1 {
                return false;
            }
            let mut address = PeerAddress::default();
            address.get_from(&message).is_ok()
                && address.ip == peer.ip()
                && (method == METHOD_CREATE_PERMISSION || address.port == peer.port())
        }
        _ => false,
    }
}

fn denied() -> webrtc_util::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "TURN may contact only the voice media server").into()
}

#[async_trait]
impl Conn for TurnSocket {
    async fn connect(&self, _address: SocketAddr) -> webrtc_util::Result<()> {
        Err(denied())
    }

    async fn recv(&self, bytes: &mut [u8]) -> webrtc_util::Result<usize> {
        Ok(self.recv_from(bytes).await?.0)
    }

    async fn recv_from(&self, bytes: &mut [u8]) -> webrtc_util::Result<(usize, SocketAddr)> {
        match self {
            Self::Listener { socket, peer, budget, admitted } => loop {
                let (size, source) = socket.recv_from(bytes).await?;
                if accept_control(&bytes[..size], *peer, source, budget, admitted) {
                    return Ok((size, source));
                }
            },
            Self::Allocation { peer, socket, closed } => {
                let mut closing = closed.subscribe();
                let guard = socket.read().await;
                if let Some((socket, _)) = guard.as_ref() {
                    tokio::select! {
                        biased;
                        _ = closing.wait_for(|done| *done) => (),
                        result = socket.recv(bytes) => return Ok((result?, *peer)),
                    }
                }
                drop(guard);
                // TURN cancels this receive when the allocation drops, returning an error
                // here would let its old receive task delete an allocation reusing the tuple
                pending().await
            }
        }
    }

    async fn send(&self, _bytes: &[u8]) -> webrtc_util::Result<usize> {
        Err(denied())
    }

    async fn send_to(&self, bytes: &[u8], target: SocketAddr) -> webrtc_util::Result<usize> {
        match self {
            Self::Listener { socket, .. } => Ok(socket.send_to(bytes, target).await?),
            Self::Allocation { peer, socket, closed } if target == *peer => {
                let mut closing = closed.subscribe();
                let guard = socket.read().await;
                let (socket, _) = guard.as_ref().ok_or_else(denied)?;
                tokio::select! {
                    biased;
                    _ = closing.wait_for(|done| *done) => Err(denied()),
                    result = socket.send(bytes) => Ok(result?),
                }
            }
            Self::Allocation { .. } => Err(denied()),
        }
    }

    fn local_addr(&self) -> webrtc_util::Result<SocketAddr> {
        match self {
            Self::Listener { socket, .. } => Ok(socket.local_addr()?),
            Self::Allocation { socket, .. } => match socket.try_read().map_err(|_| denied())?.as_ref() {
                Some((socket, _)) => Ok(socket.local_addr()?),
                None => Err(denied()),
            },
        }
    }

    fn remote_addr(&self) -> Option<SocketAddr> {
        match self {
            Self::Listener { .. } => None,
            Self::Allocation { peer, .. } => Some(*peer),
        }
    }

    async fn close(&self) -> webrtc_util::Result<()> {
        // TURN also calls [close] on the shared listener when an allocation ends
        if let Self::Allocation { socket, closed, .. } = self {
            closed.send_replace(true);
            socket.write().await.take();
        }
        Ok(())
    }

    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use turn::client::{Client, ClientConfig};

    #[tokio::test]
    async fn relays_bidirectionally_to_the_fixed_voice_peer() {
        let local = "127.0.0.1:0".parse().unwrap();
        let media = UdpSocket::bind(local).await.unwrap();
        let media_bind = media.local_addr().unwrap();
        let peer = "192.0.2.1:60000".parse().unwrap();
        let relay = Relay::bind(local, local, media_bind, peer).await.unwrap();
        let credentials = relay.credentials(1, 2, 3).unwrap();
        let server = credentials.urls.trim_start_matches("turn:").trim_end_matches("?transport=udp");
        let client = Client::new(ClientConfig {
            stun_serv_addr: server.into(),
            turn_serv_addr: server.into(),
            username: credentials.username,
            password: credentials.credential,
            realm: TURN_REALM.into(),
            software: "Campfire loopback test".into(),
            rto_in_ms: 10,
            conn: Arc::new(UdpSocket::bind(local).await.unwrap()),
            vnet: None,
        })
        .await
        .unwrap();
        client.listen().await.unwrap();

        tokio::time::timeout(Duration::from_secs(3), async {
            let allocation = client.allocate().await.unwrap();
            allocation.send_to(b"toward the SFU", peer).await.unwrap();
            let mut buf = [0; 128];
            let (len, relay_socket) = media.recv_from(&mut buf).await.unwrap();
            assert_eq!(&buf[..len], b"toward the SFU");
            media.send_to(b"toward the client", relay_socket).await.unwrap();
            let (len, source) = allocation.recv_from(&mut buf).await.unwrap();
            assert_eq!(source, peer);
            assert_eq!(&buf[..len], b"toward the client");
            let ident = Identity { room_id: 1, user_id: 2, session_id: 3 };
            assert!(relay.identities().await.unwrap().contains(&ident));
            relay.prune(&[]).await.unwrap();
            assert_eq!(relay.admitted.lock().unwrap().len(), 1);
            relay.prune(&[ident]).await.unwrap();
            assert!(relay.identities().await.unwrap().is_empty());
            assert!(relay.admitted.lock().unwrap().is_empty());
            assert!(UdpSocket::bind(relay_socket).await.is_ok(), "pruning must release the relay UDP port");
            client.send_binding_request().await.expect("pruning must leave the shared TURN listener open");
        })
        .await
        .unwrap();
        client.close().await.unwrap();
        relay.server.close().await.unwrap();
    }

    #[tokio::test]
    async fn allocation_socket_rejects_other_destinations_and_has_a_capacity() {
        let media = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = media.local_addr().unwrap();
        let peer = "192.0.2.1:60000".parse().unwrap();
        let relay = MediaRelay { slots: Arc::new(Semaphore::new(1)), local, peer, advertised_ip: peer.ip() };
        let (socket, _) = relay.allocate_conn(true, 0).await.unwrap();
        assert!(relay.allocate_conn(true, 0).await.is_err());
        assert!(socket.send_to(b"blocked", local).await.is_err());
        assert!(socket.send_to(b"blocked", SocketAddr::new(peer.ip(), peer.port() - 1)).await.is_err());
        let allocation_addr = socket.local_addr().unwrap();
        socket.close().await.unwrap();
        socket.close().await.unwrap();
        assert!(socket.send_to(b"closed", peer).await.is_err());
        assert!(UdpSocket::bind(allocation_addr).await.is_ok());
        assert!(relay.allocate_conn(true, 0).await.is_ok());
    }
}
