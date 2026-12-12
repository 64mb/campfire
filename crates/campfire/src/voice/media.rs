use std::io;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use str0m::change::SdpOffer;
use str0m::format::Codec;
use str0m::media::{Direction, MediaData, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{Command, Identity, Joined, Participant, ROOM_CAPACITY, SERVER_CAPACITY, VoiceError};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const ICE_DISCONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_DATAGRAM_BYTES: usize = 2048;

pub(super) struct MediaServer {
    socket: UdpSocket,
    address: SocketAddr,
    candidate: Candidate,
    peers: Vec<Peer>,
    start: Instant,
}

struct Peer {
    identity: Identity,
    id: String,
    slot: usize,
    rtc: Rtc,
    microphone: Mid,
    downlinks: [Mid; ROOM_CAPACITY],
    timeout: Instant,
    last_connected: Instant,
    has_connected: bool,
    clock: Option<AudioClock>,
    last_downlink_time: [u64; ROOM_CAPACITY],
}

struct AudioClock {
    source: u64,
    outgoing: u64,
}

impl MediaServer {
    pub(super) fn new(socket: UdpSocket, mut address: SocketAddr) -> io::Result<Self> {
        if address.port() == 0 {
            address.set_port(socket.local_addr()?.port());
        }
        let candidate = Candidate::host(address, Protocol::Udp).map_err(io::Error::other)?;
        Ok(Self { socket, address, candidate, peers: Vec::new(), start: Instant::now() })
    }

    pub(super) async fn run(mut self, mut commands: mpsc::Receiver<Command>) {
        let mut buffer = [0; MAX_DATAGRAM_BYTES + 1];
        loop {
            let now = Instant::now();
            let timeout = self.drive(now);
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.handle_command(command),
                    None => break,
                },
                packet = self.socket.recv_from(&mut buffer) => match packet {
                    Ok((size, source)) if size <= MAX_DATAGRAM_BYTES => self.receive(source, &buffer[..size]),
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!(%error, "voice UDP receive failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                },
                _ = tokio::time::sleep_until(timeout.into()) => {}
            }
        }
        self.remove_peers(|_| true);
    }

    fn remove_peers(&mut self, mut remove: impl FnMut(&Peer) -> bool) {
        self.peers.retain_mut(|peer| {
            if !remove(peer) {
                return true;
            }
            peer.close(&self.socket);
            false
        });
    }

    fn handle_command(&mut self, command: Command) {
        match command {
            Command::Join { identity, sdp, result } => {
                if result.is_closed() {
                    return;
                }
                match self.prepare_join(identity, &sdp) {
                    Ok((mut peer, joined)) => {
                        if result.send(Ok(joined)).is_ok() {
                            peer.drain(&self.socket, |_| {});
                            self.peers.push(peer);
                        }
                    }
                    Err(error) => {
                        let _ = result.send(Err(error));
                    }
                }
            }
            Command::Leave { identity, id, result } => {
                self.remove_peers(|peer| peer.identity == identity && peer.id == id);
                let _ = result.send(());
            }
            Command::EvictRoom { room_id, result } => {
                self.remove_peers(|peer| peer.identity.room_id == room_id);
                let _ = result.send(());
            }
            Command::IsJoined { identity, id, result } => {
                let found = self.peers.iter().any(|peer| peer.identity == identity && peer.id == id);
                let _ = result.send(found);
            }
            Command::Participants { room_id, result } => {
                let mut participants: Vec<_> = self
                    .peers
                    .iter()
                    .filter(|peer| peer.identity.room_id == room_id && peer.rtc.is_connected())
                    .map(|peer| Participant { user_id: peer.identity.user_id, slot: peer.slot })
                    .collect();
                participants.sort_unstable_by_key(|peer| peer.slot);
                let _ = result.send(participants);
            }
            Command::Identities { result } => {
                let _ = result.send(self.peers.iter().map(|peer| peer.identity).collect());
            }
            Command::Revoke { identities, result } => {
                self.remove_peers(|peer| identities.contains(&peer.identity));
                let _ = result.send(());
            }
        }
    }

    fn prepare_join(&self, identity: Identity, sdp: &str) -> Result<(Peer, Joined), VoiceError> {
        if self.peers.iter().any(|peer| peer.identity.room_id == identity.room_id && peer.identity.user_id == identity.user_id) {
            return Err(VoiceError::AlreadyJoined);
        }
        if self.peers.len() >= SERVER_CAPACITY {
            return Err(VoiceError::AtCapacity);
        }
        let slot = (0..ROOM_CAPACITY)
            .find(|slot| !self.peers.iter().any(|peer| peer.identity.room_id == identity.room_id && peer.slot == *slot))
            .ok_or(VoiceError::RoomFull)?;
        let offer = SdpOffer::from_sdp_string(sdp).map_err(|_| VoiceError::InvalidOffer)?;
        let (microphone, downlinks) = validate_offer(&offer)?;
        let now = Instant::now();
        let mut rtc = RtcConfig::new()
            .set_ice_lite(true)
            // allow brief reordering without holding later voice frames for a lost packet
            .set_reordering_timeout_audio(Some(Duration::from_millis(60)))
            .clear_codecs()
            .enable_opus(true, false)
            .build(now);
        rtc.add_local_candidate(self.candidate.clone());
        let answer = rtc.sdp_api().accept_offer(offer).map_err(|_| VoiceError::InvalidOffer)?;
        if std::iter::once(microphone)
            .chain(downlinks)
            .any(|mid| rtc.media(mid).is_none_or(|media| media.disabled() || media.kind() != MediaKind::Audio))
        {
            return Err(VoiceError::InvalidOffer);
        }
        let id = Uuid::new_v4().to_string();
        let joined = Joined { id: id.clone(), sdp: answer.to_sdp_string(), slot };
        let peer = Peer {
            identity,
            id,
            slot,
            rtc,
            microphone,
            downlinks,
            timeout: now,
            last_connected: now,
            has_connected: false,
            clock: None,
            last_downlink_time: [0; ROOM_CAPACITY],
        };
        Ok((peer, joined))
    }

    fn receive(&mut self, source: SocketAddr, bytes: &[u8]) {
        let Ok(packet) = Receive::new(Protocol::Udp, source, self.address, bytes) else {
            return;
        };
        let input = Input::Receive(Instant::now(), packet);
        if let Some(index) = self.peers.iter().position(|peer| peer.rtc.accepts(&input)) {
            self.process_input(index, input);
        }
    }

    fn drive(&mut self, now: Instant) -> Instant {
        for index in 0..self.peers.len() {
            if self.peers[index].timeout <= now {
                self.process_input(index, Input::Timeout(now));
            }
            let peer = &mut self.peers[index];
            if peer.rtc.is_connected() {
                peer.has_connected = true;
                peer.last_connected = now;
            }
        }
        self.remove_peers(|peer| {
            let timeout = if peer.has_connected { ICE_DISCONNECT_TIMEOUT } else { HANDSHAKE_TIMEOUT };
            !peer.rtc.is_alive() || now.saturating_duration_since(peer.last_connected) >= timeout
        });
        self.peers.iter().map(|peer| peer.timeout).fold(now + Duration::from_secs(1), Instant::min).max(now + Duration::from_millis(1))
    }

    fn process_input(&mut self, index: usize, input: Input<'_>) {
        let sender = &mut self.peers[index];
        if sender.rtc.handle_input(input).is_err() {
            sender.rtc.disconnect();
            return;
        }
        let mut frames = Vec::new();
        sender.drain(&self.socket, |frame| frames.push(frame));
        if !sender.rtc.is_connected() {
            return;
        }
        let room_id = sender.identity.room_id;
        let slot = sender.slot;
        // drain each downlink write before another mutation, without waiting for a timer tick
        for frame in frames {
            let timestamp = self.peers[index].timestamp(self.start, &frame);
            for receiver in &mut self.peers {
                if receiver.identity.room_id == room_id && receiver.slot != slot && receiver.rtc.is_connected() {
                    receiver.forward(&self.socket, slot, timestamp, &frame);
                }
            }
        }
    }
}

fn validate_offer(offer: &SdpOffer) -> Result<(Mid, [Mid; ROOM_CAPACITY]), VoiceError> {
    let lines = &offer.media_lines;
    if lines.len() != ROOM_CAPACITY + 1 {
        return Err(VoiceError::InvalidOffer);
    }
    for (index, line) in lines.iter().enumerate() {
        let direction = if index == 0 { Direction::SendOnly } else { Direction::RecvOnly };
        if !line.typ.is_media()
            || line.check_consistent().is_some()
            || line.direction() != direction
            || !line.rtp_params().iter().any(|params| params.spec().codec == Codec::Opus)
        {
            return Err(VoiceError::InvalidOffer);
        }
    }
    let downlinks = std::array::from_fn(|index| lines[index + 1].mid());
    Ok((lines[0].mid(), downlinks))
}

impl Peer {
    fn drain(&mut self, socket: &UdpSocket, mut audio: impl FnMut(MediaData)) {
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(timeout)) => {
                    self.timeout = timeout;
                    break;
                }
                Ok(Output::Transmit(packet)) => {
                    let _ = socket.try_send_to(&packet.contents, packet.destination);
                }
                Ok(Output::Event(Event::MediaData(frame))) if frame.mid == self.microphone => audio(frame),
                Ok(Output::Event(_)) => {}
                Err(_) => {
                    self.rtc.disconnect();
                    break;
                }
            }
        }
    }

    fn close(&mut self, socket: &UdpSocket) {
        if self.rtc.is_alive() && self.rtc.close().is_ok() {
            self.drain(socket, |_| {});
        }
    }

    fn timestamp(&mut self, start: Instant, frame: &MediaData) -> u64 {
        // keep the sender's cadence and rebase its clock when a new peer takes this slot
        let arrival = frame.network_time.saturating_duration_since(start).as_micros() as u64;
        let source = frame.time.as_micros();
        if let Some(clock) = &self.clock
            && let Some(delta) = source.checked_sub(clock.source)
            && let Some(projected) = clock.outgoing.checked_add(delta)
            && projected.abs_diff(arrival) < 500_000
        {
            return projected;
        }
        self.clock = Some(AudioClock { source, outgoing: arrival });
        arrival
    }

    fn forward(&mut self, socket: &UdpSocket, slot: usize, timestamp: u64, frame: &MediaData) {
        let Some(writer) = self.rtc.writer(self.downlinks[slot]) else {
            return;
        };
        let Some(pt) = writer.match_params(frame.params) else {
            return;
        };
        let time = timestamp.max(self.last_downlink_time[slot] + 21);
        if writer.write(pt, frame.network_time, MediaTime::from_micros(time), frame.data.clone()).is_ok() {
            self.last_downlink_time[slot] = time;
            self.drain(socket, |_| {});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Voice;
    use str0m::change::SdpAnswer;

    const LOOPBACK: &str = "127.0.0.1:0";
    const OPUS_SILENCE: &[u8] = &[0xf8, 0xff, 0xfe];

    struct Client {
        socket: UdpSocket,
        rtc: Rtc,
        microphone: Mid,
        downlinks: Vec<Mid>,
        received: Vec<MediaData>,
    }

    impl Client {
        async fn join(voice: &Voice, room_id: i64, user_id: i64) -> (Self, Joined) {
            let socket = UdpSocket::bind(LOOPBACK).await.unwrap();
            let mut rtc = RtcConfig::new().clear_codecs().enable_opus(true, false).build(Instant::now());
            rtc.add_local_candidate(Candidate::host(socket.local_addr().unwrap(), Protocol::Udp).unwrap());
            let mut changes = rtc.sdp_api();
            let microphone = changes.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
            let downlinks =
                (0..ROOM_CAPACITY).map(|_| changes.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None)).collect();
            let (offer, pending) = changes.apply().unwrap();
            let joined = voice.join(room_id, user_id, 10 + user_id, offer.to_sdp_string()).await.unwrap();
            let answer = SdpAnswer::from_sdp_string(&joined.sdp).unwrap();
            rtc.sdp_api().accept_answer(pending, answer).unwrap();
            (Self { socket, rtc, microphone, downlinks, received: Vec::new() }, joined)
        }

        async fn pump(&mut self) {
            self.pump_with_rtp_action(RtpAction::Send).await;
        }

        async fn pump_with_rtp_action(&mut self, action: RtpAction) -> bool {
            self.rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
            let acted = self.drain(action).await;
            let mut buffer = [0; MAX_DATAGRAM_BYTES];
            while let Ok((size, source)) = self.socket.try_recv_from(&mut buffer) {
                let packet = Receive::new(Protocol::Udp, source, self.socket.local_addr().unwrap(), &buffer[..size]).unwrap();
                self.rtc.handle_input(Input::Receive(Instant::now(), packet)).unwrap();
                self.drain(RtpAction::Send).await;
            }
            acted
        }

        async fn drain(&mut self, action: RtpAction) -> bool {
            let mut acted = false;
            loop {
                match self.rtc.poll_output().unwrap() {
                    Output::Transmit(packet) => {
                        if !acted && is_rtp_packet(&packet.contents) {
                            match action {
                                RtpAction::Drop => {
                                    acted = true;
                                    continue;
                                }
                                RtpAction::Replay => {
                                    acted = true;
                                    self.socket.send_to(&packet.contents, packet.destination).await.unwrap();
                                }
                                RtpAction::Send => {}
                            }
                        }
                        self.socket.send_to(&packet.contents, packet.destination).await.unwrap();
                    }
                    Output::Event(Event::MediaData(frame)) => self.received.push(frame),
                    Output::Event(_) => {}
                    Output::Timeout(_) => break,
                }
            }
            acted
        }

        fn send_audio(&mut self, millis: u64) {
            let writer = self.rtc.writer(self.microphone).unwrap();
            let pt = writer.payload_params().next().unwrap().pt();
            writer.write(pt, Instant::now(), MediaTime::from_millis(millis), OPUS_SILENCE).unwrap();
        }
    }

    enum RtpAction {
        Send,
        Drop,
        Replay,
    }

    fn is_rtp_packet(packet: &[u8]) -> bool {
        packet.len() >= 12 && packet[0] >> 6 == 2 && !(192..=223).contains(&packet[1])
    }

    #[tokio::test]
    async fn rejects_duplicate_joins_and_ignores_stale_leave() {
        let address = LOOPBACK.parse().unwrap();
        let voice = Voice::bind(address, address).await.unwrap();
        let (_, first) = Client::join(&voice, 1, 1).await;
        assert!(matches!(voice.join(1, 1, 12, "duplicate".into()).await, Err(VoiceError::AlreadyJoined)));
        assert!(voice.is_joined(1, 1, 11, &first.id).await.unwrap());
        assert!(!voice.is_joined(1, 1, 12, &first.id).await.unwrap());
        voice.leave(1, 1, 11, &first.id).await.unwrap();
        let (_, replacement) = Client::join(&voice, 1, 1).await;
        assert_ne!(first.id, replacement.id);
        assert_eq!(first.slot, replacement.slot);
        voice.leave(1, 1, 11, &first.id).await.unwrap();
        assert!(voice.is_joined(1, 1, 11, &replacement.id).await.unwrap());
    }

    #[tokio::test]
    async fn forwards_overlapping_audio_to_separate_slots_in_the_same_room() {
        let address = LOOPBACK.parse().unwrap();
        let voice = Voice::bind(address, address).await.unwrap();
        let (mut sender, joined) = Client::join(&voice, 1, 1).await;
        let (mut listener, _) = Client::join(&voice, 1, 2).await;
        let (mut second_sender, second_joined) = Client::join(&voice, 1, 3).await;
        let (mut other_room, _) = Client::join(&voice, 2, 4).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                sender.pump().await;
                second_sender.pump().await;
                listener.pump().await;
                other_room.pump().await;
                if [&sender, &second_sender, &listener, &other_room].iter().all(|client| client.rtc.is_connected()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        let frame_count = 15;
        for frame in 0..frame_count {
            sender.send_audio(frame * 20);
            second_sender.send_audio(frame * 20);
            if frame == 0 {
                assert!(sender.pump_with_rtp_action(RtpAction::Replay).await, "test must replay an encrypted RTP datagram");
            } else {
                sender.pump().await;
            }
            second_sender.pump().await;
            listener.pump().await;
            other_room.pump().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while listener.received.len() < 2 * frame_count as usize || second_sender.received.len() < frame_count as usize {
                sender.pump().await;
                second_sender.pump().await;
                listener.pump().await;
                other_room.pump().await;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("listener should receive both overlapping streams");
        for slot in [joined.slot, second_joined.slot] {
            let frames: Vec<_> = listener.received.iter().filter(|frame| frame.mid == listener.downlinks[slot]).collect();
            assert_eq!(frames.len(), frame_count as usize);
            assert!(frames.iter().all(|frame| &*frame.data == OPUS_SILENCE));
            assert!(frames.windows(2).all(|pair| pair[1].time.as_micros() - pair[0].time.as_micros() == 20_000));
        }
        assert!(sender.received.iter().all(|frame| frame.mid == sender.downlinks[second_joined.slot]));
        assert!(second_sender.received.iter().all(|frame| frame.mid == second_sender.downlinks[joined.slot]));
        assert_eq!(second_sender.received.len(), frame_count as usize);
        assert!(other_room.received.is_empty());
        assert_eq!(voice.participants(1).await.unwrap().len(), 3);

        voice.revoke(vec![Identity { room_id: 1, user_id: 1, session_id: 11 }]).await.unwrap();
        assert_eq!(voice.participants(1).await.unwrap().len(), 2);
        assert_eq!(voice.participants(2).await.unwrap().len(), 1);
        tokio::time::timeout(Duration::from_secs(1), async {
            while sender.rtc.is_alive() {
                sender.pump().await;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a revoked client should receive a transport shutdown");
    }

    #[tokio::test]
    async fn emits_buffered_audio_after_a_dropped_rtp_packet_within_250ms() {
        let address = LOOPBACK.parse().unwrap();
        let voice = Voice::bind(address, address).await.unwrap();
        let (mut sender, _) = Client::join(&voice, 1, 1).await;
        let (mut listener, _) = Client::join(&voice, 1, 2).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                sender.pump().await;
                listener.pump().await;
                if sender.rtc.is_connected() && listener.rtc.is_connected() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();

        sender.send_audio(0);
        sender.pump().await;
        tokio::time::timeout(Duration::from_secs(1), async {
            while listener.received.is_empty() {
                sender.pump().await;
                listener.pump().await;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("initial RTP frame should arrive");

        sender.send_audio(20);
        assert!(sender.pump_with_rtp_action(RtpAction::Drop).await, "test must drop an outgoing RTP packet");
        for timestamp in [40, 60, 80] {
            sender.send_audio(timestamp);
            sender.pump().await;
        }

        tokio::time::timeout(Duration::from_millis(250), async {
            while listener.received.len() < 4 {
                sender.pump().await;
                listener.pump().await;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("all buffered frames after the RTP gap should be emitted within 250ms");
        let first = listener.received[0].time.as_micros();
        let offsets: Vec<_> = listener.received.iter().map(|frame| frame.time.as_micros() - first).collect();
        assert_eq!(offsets, [0, 40_000, 60_000, 80_000]);
    }
}
