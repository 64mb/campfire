mod audio;
mod turn;

use std::{
    collections::VecDeque,
    io::ErrorKind,
    net::{SocketAddr, ToSocketAddrs, UdpSocket},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use opus::{Application, Channels, Decoder, Encoder};
use str0m::{
    Candidate, Event, Input, Output, Rtc, RtcConfig,
    change::SdpAnswer,
    media::{Direction, MediaKind, MediaTime, Mid},
    net::{Protocol, Receive},
};

use crate::{
    api::{Api, Result},
    cable::Notifications,
};
use audio::{Audio, FRAME, RATE};

const SLOTS: usize = 4;
const FRAME_TIME: Duration = Duration::from_millis(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, Default)]
pub enum CallStatus {
    #[default]
    Connecting,
    Connected,
    Ended(Option<String>),
}

struct Control {
    #[cfg(test)]
    block_direct: bool,
    #[cfg(test)]
    turn_destination: Option<SocketAddr>,
    stop: AtomicBool,
    mic_epoch: Arc<AtomicU64>,
    status: Mutex<CallStatus>,
}

impl Default for Control {
    fn default() -> Self {
        // require an explicit unmute before sending live audio on a new call
        Self {
            #[cfg(test)]
            block_direct: false,
            #[cfg(test)]
            turn_destination: None,
            stop: AtomicBool::new(false),
            mic_epoch: Arc::new(AtomicU64::new(1)),
            status: Mutex::default(),
        }
    }
}

pub struct Call {
    pub room: u64,
    control: Arc<Control>,
}

impl Call {
    pub fn start(api: Api, room: u64, notifications: Arc<Notifications>) -> Self {
        let control = Arc::new(Control::default());
        let task = control.clone();
        thread::spawn(move || {
            let error = run(&api, room, &task, &notifications, || Audio::start(task.mic_epoch.clone())).err();
            set_status(&task, CallStatus::Ended(error), &notifications);
        });
        Self { room, control }
    }

    pub fn status(&self) -> CallStatus {
        self.control.status.lock().unwrap().clone()
    }
    pub fn muted(&self) -> bool {
        !self.control.mic_epoch.load(Ordering::Acquire).is_multiple_of(2)
    }
    pub fn toggle_mute(&self) {
        let status = self.control.status.lock().unwrap();
        if matches!(*status, CallStatus::Connected) && !self.leaving() {
            self.control.mic_epoch.fetch_add(1, Ordering::AcqRel);
        }
    }
    pub fn leave(&self) {
        let _status = self.control.status.lock().unwrap();
        self.control.stop.store(true, Ordering::Release);
        self.control.mic_epoch.fetch_or(1, Ordering::AcqRel);
    }
    pub fn leaving(&self) -> bool {
        self.control.stop.load(Ordering::Acquire)
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.leave();
    }
}

fn set_status(control: &Control, status: CallStatus, notifications: &Notifications) {
    let mut current = control.status.lock().unwrap();
    if matches!(status, CallStatus::Ended(_)) || !control.stop.load(Ordering::Acquire) {
        if matches!(status, CallStatus::Connecting) {
            control.mic_epoch.fetch_or(1, Ordering::AcqRel);
        }
        *current = status;
        drop(current);
        notifications.wake();
    }
}

fn run<A: VoiceAudio>(
    api: &Api,
    room: u64,
    control: &Control,
    notifications: &Notifications,
    start_audio: impl FnMut() -> Result<A>,
) -> Result<()> {
    if control.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let status = api.voice_status(room)?;
    if !(status.enabled && status.available) {
        return Err("Voice is unavailable in this room".into());
    }
    if control.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let socket = media_socket(api.origin())?;
    let local_address = socket.local_addr().map_err(|_| "Could not read the voice socket address")?;
    let mut rtc = rtc_config().build(Instant::now());
    let candidate = Candidate::host(local_address, Protocol::Udp).map_err(|_| "Could not configure a voice candidate")?;
    rtc.add_local_candidate(candidate);
    let mut changes = rtc.sdp_api();
    let microphone = changes.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let downlinks = std::array::from_fn(|_| changes.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None));
    let (offer, pending) = changes.apply().ok_or("Could not build a voice offer")?;
    if control.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let peer = api.join_voice(room, offer.to_sdp_string())?;
    let result = if control.stop.load(Ordering::Acquire) {
        Ok(())
    } else {
        (|| {
            let answer = SdpAnswer::from_sdp_string(&peer.sdp).map_err(|_| "Campfire returned an invalid voice answer")?;
            rtc.sdp_api().accept_answer(pending, answer).map_err(|_| "Could not accept the voice answer")?;
            let identities = Tracks { microphone, downlinks, own_slot: peer.slot };
            transport(&socket, status.ice_servers, rtc, identities, control, notifications, start_audio)
        })()
    };
    let cleanup =
        api.leave_voice(room, &peer.id).map_err(|error| format!("Voice stopped locally, but the server did not confirm leave: {error}"));
    match (result, cleanup) {
        (Err(transport), Err(leave)) => Err(format!("{transport}. {leave}")),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

fn rtc_config() -> RtcConfig {
    // let audio resume promptly after loss rather than waiting on the default reorder window
    RtcConfig::new().clear_codecs().enable_opus(true, false).set_reordering_size_audio(3).set_reordering_timeout_audio(Some(FRAME_TIME * 2))
}

fn media_socket(origin: &str) -> Result<UdpSocket> {
    // get the outgoing interface without transmitting voice to the web endpoint
    let url = reqwest::Url::parse(origin).map_err(|_| "The Campfire origin is invalid")?;
    let host = url.host_str().ok_or("The Campfire origin has no host")?;
    let port = url.port_or_known_default().ok_or("The Campfire origin has no port")?;
    let server = (host, port)
        .to_socket_addrs()
        .map_err(|_| "Could not resolve the Campfire server")?
        .find(SocketAddr::is_ipv4)
        .ok_or("The Campfire IPv4 address is unavailable")?;
    let probe = UdpSocket::bind("0.0.0.0:0").map_err(|_| "Could not open a voice socket")?;
    probe.connect(server).map_err(|_| "No route to the voice server")?;
    let local_ip = probe.local_addr().map_err(|_| "Could not select a local voice interface")?.ip();
    let socket = UdpSocket::bind((local_ip, 0)).map_err(|_| "Could not bind the voice socket")?;
    socket.set_read_timeout(Some(Duration::from_millis(5))).map_err(|_| "Could not set the voice socket timeout")?;
    Ok(socket)
}

struct Tracks {
    microphone: Mid,
    downlinks: [Mid; SLOTS],
    own_slot: usize,
}

impl Tracks {
    fn peer_slot(&self, mid: Mid) -> Option<usize> {
        self.downlinks.iter().position(|candidate| *candidate == mid).filter(|slot| *slot != self.own_slot)
    }
}

struct Devices<A> {
    audio: Option<A>,
    disconnected_since: Instant,
}

impl<A> Devices<A> {
    fn new(now: Instant) -> Self {
        Self { audio: None, disconnected_since: now }
    }

    fn update(&mut self, connected: bool, now: Instant, control: &Control, start: impl FnOnce() -> Result<A>) -> Result<()> {
        if control.stop.load(Ordering::Acquire) {
            self.audio = None;
        } else if connected {
            if self.audio.is_none() {
                let audio = start();
                if !control.stop.load(Ordering::Acquire) {
                    self.audio = Some(audio?);
                }
            }
        } else {
            if self.audio.take().is_some() {
                self.disconnected_since = now;
            }
            if now.saturating_duration_since(self.disconnected_since) >= CONNECT_TIMEOUT {
                return Err("Voice could not connect over UDP. Check the network and try again.".into());
            }
        }
        Ok(())
    }
}

fn capture_epoch(control: &Control, overdue: Duration) -> u64 {
    // a full capture ring drops new samples, so invalidate the backlog after a stall
    if overdue >= FRAME_TIME * 3 {
        control.mic_epoch.fetch_add(2, Ordering::AcqRel).wrapping_add(2)
    } else {
        control.mic_epoch.load(Ordering::Acquire)
    }
}

fn microphone_frame(audio: &mut impl VoiceAudio, epoch: u64) -> [f32; FRAME] {
    let captured = audio.capture(epoch);
    if epoch.is_multiple_of(2) { captured } else { [0.0; FRAME] }
}

trait VoiceAudio {
    fn capture(&mut self, epoch: u64) -> [f32; FRAME];
    fn play(&mut self, frame: &[f32]);
    fn failed(&self) -> bool;
}

impl VoiceAudio for Audio {
    fn capture(&mut self, epoch: u64) -> [f32; FRAME] {
        self.capture(epoch)
    }
    fn play(&mut self, frame: &[f32]) {
        self.play(frame);
    }
    fn failed(&self) -> bool {
        self.failed()
    }
}

fn transport<A: VoiceAudio>(
    socket: &UdpSocket,
    ice_servers: Vec<crate::api::IceServer>,
    mut rtc: Rtc,
    ids: Tracks,
    control: &Control,
    notifications: &Notifications,
    mut start_audio: impl FnMut() -> Result<A>,
) -> Result<()> {
    if ids.own_slot >= SLOTS {
        return Err("Campfire returned an invalid voice slot".into());
    }
    let local_address = socket.local_addr().map_err(|_| "Could not read the voice socket address")?;
    #[cfg(test)]
    let ice_servers = ice_servers
        .into_iter()
        .map(|mut server| {
            if let Some(address) = control.turn_destination
                && server.urls.starts_with("turn:")
            {
                server.urls = format!("turn:{address}");
            }
            server
        })
        .collect();
    let mut servers = Some(ice_servers);
    let mut relay = None;
    let mut mixer = Mixer::new()?;
    let mut encoder = Encoder::new(RATE, Channels::Mono, Application::Voip).map_err(|_| "Could not initialize the voice encoder")?;
    let mut sample_index = 0;
    let mut encoder_epoch = 0;
    let start = Instant::now();
    let mut devices = Devices::new(start);
    let mut next_frame = start;
    let mut packet = [0; 2048];
    let mut compressed = [0; 1275];
    while !control.stop.load(Ordering::Acquire) {
        let now = Instant::now();
        if !rtc.is_connected()
            && now.duration_since(devices.disconnected_since) >= Duration::from_millis(500)
            && let Some(servers) = servers.take()
        {
            relay = turn::Relay::start(servers);
        }
        if let Some(relay) = &mut relay {
            relay.poll(&mut rtc, local_address);
        }
        rtc.handle_input(Input::Timeout(Instant::now())).map_err(|_| "The voice transport stopped")?;
        let mut network_deadline = now;
        for _ in 0..128 {
            match rtc.poll_output().map_err(|_| "The voice transport stopped")? {
                Output::Timeout(deadline) => {
                    network_deadline = deadline;
                    break;
                }
                Output::Transmit(packet) => {
                    if relay.as_ref().is_some_and(|relay| relay.send(packet.source, packet.destination, &packet.contents)) {
                        continue;
                    }
                    #[cfg(test)]
                    if control.block_direct {
                        continue;
                    }
                    // routing errors on the direct path must leave the relay path usable
                    let _ = socket.send_to(&packet.contents, packet.destination);
                }
                Output::Event(Event::MediaData(data)) => {
                    if rtc.is_connected()
                        && let Some(slot) = ids.peer_slot(data.mid)
                    {
                        mixer.receive(slot, &data.data, now);
                    }
                }
                Output::Event(_) => {}
            }
        }
        let was_running = devices.audio.is_some();
        devices.update(rtc.is_connected(), now, control, &mut start_audio)?;
        if control.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        match (was_running, devices.audio.is_some()) {
            (true, false) => {
                mixer = Mixer::new()?;
                set_status(control, CallStatus::Connecting, notifications);
            }
            (false, true) => {
                encoder.reset_state().map_err(|_| "Could not reset the voice encoder")?;
                encoder_epoch = control.mic_epoch.load(Ordering::Acquire);
                set_status(control, CallStatus::Connected, notifications);
                next_frame = Instant::now();
            }
            _ => {}
        }
        if let Some(audio) = &mut devices.audio {
            if audio.failed() {
                return Err("An audio device disconnected".into());
            }
            if now >= next_frame {
                let epoch = capture_epoch(control, now - next_frame);
                next_frame = (next_frame + FRAME_TIME).max(now + FRAME_TIME / 2);
                let microphone = microphone_frame(audio, epoch);
                audio.play(&mixer.frame(now));
                if rtc.is_connected()
                    && let Some(writer) = rtc.writer(ids.microphone)
                {
                    let pt = writer.payload_params().next().map(|params| params.pt());
                    if let Some(pt) = pt {
                        if encoder_epoch != epoch {
                            encoder.reset_state().map_err(|_| "Could not reset the voice encoder")?;
                            encoder_epoch = epoch;
                        }
                        let size = encoder.encode_float(&microphone, &mut compressed).map_err(|_| "Could not encode voice audio")?;
                        let stamp = MediaTime::from_millis(sample_index * 20);
                        sample_index += 1;
                        let _status = control.status.lock().unwrap();
                        if !control.stop.load(Ordering::Acquire) && control.mic_epoch.load(Ordering::Acquire) == epoch {
                            writer.write(pt, now, stamp, &compressed[..size]).map_err(|_| "Could not send voice audio")?;
                        }
                        continue;
                    }
                }
            }
        }
        let until_network = network_deadline.saturating_duration_since(Instant::now());
        let until_frame = devices.audio.as_ref().map_or(Duration::from_millis(5), |_| next_frame.saturating_duration_since(Instant::now()));
        if until_network.is_zero() || until_frame.is_zero() {
            continue;
        }
        socket
            .set_read_timeout(Some(until_network.min(until_frame).min(Duration::from_millis(5))))
            .map_err(|_| "Could not set the voice timeout")?;
        match socket.recv_from(&mut packet) {
            Ok((length, source)) => {
                if let Ok(receive) = Receive::new(Protocol::Udp, source, local_address, &packet[..length]) {
                    let _ = rtc.handle_input(Input::Receive(Instant::now(), receive));
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            // keep negotiating TURN when a blocked direct route returns an ICMP error
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionRefused
                        | ErrorKind::HostUnreachable
                        | ErrorKind::NetworkUnreachable
                        | ErrorKind::PermissionDenied
                ) => {}
            Err(_) => return Err("Could not receive voice packets".into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

const PLAYOUT_BUFFER: usize = FRAME * 2;
const PLAYOUT_MAX_IDLE: Duration = Duration::from_millis(40);

struct Mixer {
    decoders: Vec<Decoder>,
    queues: [VecDeque<f32>; SLOTS],
    expires: [Option<Instant>; SLOTS],
    long_packet_tail: [usize; SLOTS],
}

impl Mixer {
    fn new() -> Result<Self> {
        let decoders = (0..SLOTS)
            .map(|_| Decoder::new(RATE, Channels::Mono))
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| "Could not initialize the voice decoder")?;
        Ok(Self {
            decoders,
            queues: std::array::from_fn(|_| VecDeque::with_capacity(PLAYOUT_BUFFER)),
            expires: [None; SLOTS],
            long_packet_tail: [0; SLOTS],
        })
    }

    fn receive(&mut self, slot: usize, packet: &[u8], now: Instant) {
        let mut samples = [0.0; RATE as usize * 120 / 1000];
        if let Ok(count) = self.decoders[slot].decode_float(packet, &mut samples, false) {
            self.enqueue(slot, &samples[..count], now);
        }
    }

    fn expire(&mut self, slot: usize, now: Instant) {
        if self.expires[slot].is_some_and(|deadline| now >= deadline) {
            self.queues[slot].clear();
            self.expires[slot] = None;
            self.long_packet_tail[slot] = 0;
        }
    }

    fn enqueue(&mut self, slot: usize, samples: &[f32], now: Instant) {
        self.expire(slot, now);
        // bound burst backlog without clipping a single long Opus packet (up to 120 ms)
        let queue = &mut self.queues[slot];
        let tail = &mut self.long_packet_tail[slot];
        let limit = PLAYOUT_BUFFER.max(samples.len() + FRAME.max(*tail)).min(7 * FRAME);
        let discard = (queue.len() + samples.len()).saturating_sub(limit);
        queue.drain(..discard);
        queue.extend(samples);
        *tail = if samples.len() > FRAME { queue.len() } else { tail.saturating_sub(discard) };
        let duration = FRAME_TIME * queue.len().div_ceil(FRAME) as u32;
        self.expires[slot] = Some(now + PLAYOUT_MAX_IDLE.max(duration + FRAME_TIME));
    }

    fn frame(&mut self, now: Instant) -> [f32; FRAME] {
        let mut frame = [0.0; FRAME];
        let mut speaking = 0;
        for slot in 0..SLOTS {
            self.expire(slot, now);
            let queue = &mut self.queues[slot];
            if queue.len() >= FRAME {
                speaking += 1;
                self.long_packet_tail[slot] = self.long_packet_tail[slot].saturating_sub(FRAME);
                for (sum, sample) in frame.iter_mut().zip(queue.drain(..FRAME)) {
                    *sum += sample;
                }
            }
        }
        for sample in &mut frame {
            *sample = (*sample / speaking.max(1) as f32).clamp(-1.0, 1.0);
        }
        frame
    }
}
