use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use ::turn::client::{Client, ClientConfig};
use str0m::{
    Candidate, Input, Rtc,
    net::{Protocol, Receive},
};
use tokio::{
    net::UdpSocket,
    runtime::{Builder, Runtime},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};
use webrtc_util::Conn;

use crate::api::IceServer;

type Packet = (SocketAddr, Vec<u8>);

enum Incoming {
    Ready(SocketAddr),
    Data(Packet),
}

pub(super) struct Relay {
    runtime: Runtime,
    worker: JoinHandle<()>,
    stop: Option<oneshot::Sender<()>>,
    outgoing: mpsc::Sender<Packet>,
    incoming: mpsc::Receiver<Incoming>,
    address: Option<SocketAddr>,
}

fn endpoint(server: &IceServer) -> Option<SocketAddr> {
    if server.username.is_empty() || server.credential.is_empty() {
        return None;
    }
    let url = server.urls.strip_prefix("turn:")?;
    let addr: SocketAddr = url.strip_suffix("?transport=udp").unwrap_or(url).parse().ok()?;
    (addr.is_ipv4() && addr.port() != 0 && !addr.ip().is_unspecified() && !addr.ip().is_multicast()).then_some(addr)
}

impl Relay {
    pub(super) fn start(servers: Vec<IceServer>) -> Option<Self> {
        let (server, address) = servers.into_iter().find_map(|s| endpoint(&s).map(|addr| (s, addr)))?;
        let runtime = Builder::new_multi_thread().worker_threads(1).enable_all().build().ok()?;
        let (outgoing, mut packets) = mpsc::channel::<Packet>(16);
        let (received, incoming) = mpsc::channel(32);
        let (stop, mut shutdown) = oneshot::channel();
        let worker = runtime.spawn(async move {
            let (client, conn, relay) = tokio::select! {
                _ = &mut shutdown => return,
                result = timeout(Duration::from_secs(4), allocate(server, address)) => {
                    let Ok(Some(allocation)) = result else { return };
                    allocation
                }
            };
            let _ = received.try_send(Incoming::Ready(relay));
            let mut buffer = [0; 2048];
            loop {
                tokio::select! {
                    _ = &mut shutdown => break,
                    Some((destination, bytes)) = packets.recv() => {
                        // creating the first permission can take several retransmissions
                        tokio::select! {
                            _ = &mut shutdown => break,
                            _ = conn.send_to(&bytes, destination) => {}
                        }
                    }
                    packet = conn.recv_from(&mut buffer) => {
                        let Ok((len, source)) = packet else { break };
                        let _ = received.try_send(Incoming::Data((source, buffer[..len].to_vec())));
                    }
                }
            }
            let _ = conn.close().await;
            let _ = client.close().await;
        });
        Some(Self { runtime, worker, stop: Some(stop), outgoing, incoming, address: None })
    }

    pub(super) fn poll(&mut self, rtc: &mut Rtc, local: SocketAddr) {
        for _ in 0..32 {
            match self.incoming.try_recv() {
                Ok(Incoming::Ready(address)) => {
                    // the ICE-lite SFU learns our relay address from the first connectivity check
                    if let Ok(candidate) = Candidate::relayed(address, local, Protocol::Udp) {
                        rtc.add_local_candidate(candidate);
                        self.address = Some(address);
                    }
                }
                Ok(Incoming::Data((source, bytes))) => {
                    if let Some(address) = self.address
                        && let Ok(packet) = Receive::new(Protocol::Udp, source, address, &bytes)
                    {
                        let _ = rtc.handle_input(Input::Receive(Instant::now(), packet));
                    }
                }
                Err(_) => break,
            }
        }
    }

    pub(super) fn send(&self, source: SocketAddr, destination: SocketAddr, bytes: &[u8]) -> bool {
        if self.address != Some(source) {
            return false;
        }
        let _ = self.outgoing.try_send((destination, bytes.to_vec()));
        true
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        drop(self.stop.take());
        self.runtime.block_on(async {
            let _ = timeout(Duration::from_millis(250), &mut self.worker).await;
        });
    }
}

async fn allocate(server: IceServer, address: SocketAddr) -> Option<(Client, impl Conn, SocketAddr)> {
    let socket = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    let client = Client::new(ClientConfig {
        stun_serv_addr: address.to_string(),
        turn_serv_addr: address.to_string(),
        username: server.username,
        password: server.credential,
        realm: String::new(),
        software: "Campfire Desktop".into(),
        rto_in_ms: 200,
        conn: Arc::new(socket),
        vnet: None,
    })
    .await
    .ok()?;
    client.listen().await.ok()?;
    let conn = client.allocate().await.ok()?;
    let relay = conn.local_addr().ok()?;
    Some((client, conn, relay))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_uses_authenticated_udp_turn_endpoints() {
        let mut server =
            IceServer { urls: "turn:127.0.0.1:3478?transport=udp".into(), username: "user".into(), credential: "password".into() };
        assert_eq!(endpoint(&server), Some("127.0.0.1:3478".parse().unwrap()));
        for url in ["stun:127.0.0.1:3478", "turn:127.0.0.1:3478?transport=tcp", "turn:0.0.0.0:3478", "turn:127.0.0.1:0"] {
            server.urls = url.into();
            assert!(endpoint(&server).is_none());
        }
        server.urls = "turn:127.0.0.1:3478".into();
        server.credential.clear();
        assert!(endpoint(&server).is_none());
    }
}
