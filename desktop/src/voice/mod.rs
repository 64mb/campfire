mod audio;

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
    media::{Direction, MediaData, MediaKind, MediaTime, Mid},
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

#[derive(Default)]
struct Control {
    stop: AtomicBool,
    mic_epoch: Arc<AtomicU64>,
    status: Mutex<CallStatus>,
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
        self.control.mic_epoch.fetch_add(1, Ordering::AcqRel);
    }
    pub fn leave(&self) {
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
    *control.status.lock().unwrap() = status;
    notifications.wake();
}

fn run<A: VoiceAudio>(
    api: &Api,
    room: u64,
    control: &Control,
    notifications: &Notifications,
    start_audio: impl FnOnce() -> Result<A>,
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
    let mut rtc = RtcConfig::new().clear_codecs().enable_opus(true, false).build(Instant::now());
    let candidate = Candidate::host(local_address, Protocol::Udp).map_err(|_| "Could not configure a voice candidate")?;
    rtc.add_local_candidate(candidate);
    let mut changes = rtc.sdp_api();
    let microphone = changes.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let downlinks = std::array::from_fn(|_| changes.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None));
    let (offer, pending) = changes.apply().ok_or("Could not build a voice offer")?;
    let peer = api.join_voice(room, offer.to_sdp_string())?;
    let result = if control.stop.load(Ordering::Acquire) {
        Ok(())
    } else {
        (|| {
            let answer = SdpAnswer::from_sdp_string(&peer.sdp).map_err(|_| "Campfire returned an invalid voice answer")?;
            rtc.sdp_api().accept_answer(pending, answer).map_err(|_| "Could not accept the voice answer")?;
            let identities = Tracks { microphone, downlinks, own_slot: peer.slot };
            transport(&socket, local_address, rtc, identities, control, notifications, start_audio)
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
    local_address: SocketAddr,
    mut rtc: Rtc,
    ids: Tracks,
    control: &Control,
    notifications: &Notifications,
    start_audio: impl FnOnce() -> Result<A>,
) -> Result<()> {
    if ids.own_slot >= SLOTS {
        return Err("Campfire returned an invalid voice slot".into());
    }
    let mut mixer = Mixer::new()?;
    let mut encoder = Encoder::new(RATE, Channels::Mono, Application::Voip).map_err(|_| "Could not initialize the voice encoder")?;
    let mut start_audio = Some(start_audio);
    let mut audio = None;
    let mut sample_index = 0;
    let mut encoder_epoch = 0;
    let start = Instant::now();
    let mut disconnected_at = start;
    let mut next_frame = start;
    let mut packet = [0; 2048];
    let mut compressed = [0; 1275];
    while !control.stop.load(Ordering::Acquire) {
        let now = Instant::now();
        rtc.handle_input(Input::Timeout(now)).map_err(|_| "The voice transport stopped")?;
        let mut network_deadline = now;
        for _ in 0..128 {
            match rtc.poll_output().map_err(|_| "The voice transport stopped")? {
                Output::Timeout(deadline) => {
                    network_deadline = deadline;
                    break;
                }
                Output::Transmit(packet) => {
                    socket.send_to(&packet.contents, packet.destination).map_err(|_| "Could not send voice packets")?;
                }
                Output::Event(Event::MediaData(data)) => {
                    if let Some(slot) = ids.downlinks.iter().position(|mid| *mid == data.mid)
                        && slot != ids.own_slot
                    {
                        mixer.receive(slot, data);
                    }
                }
                Output::Event(_) => {}
            }
        }
        if rtc.is_connected() {
            disconnected_at = now;
            if let Some(start_audio) = start_audio.take() {
                if control.stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                audio = Some(start_audio()?);
                set_status(control, CallStatus::Connected, notifications);
                next_frame = Instant::now();
            }
        } else if now.saturating_duration_since(disconnected_at) >= CONNECT_TIMEOUT {
            return Err("Voice could not connect over UDP. Check the network and try again.".into());
        }
        if let Some(audio) = &mut audio {
            if audio.failed() {
                return Err("An audio device disconnected".into());
            }
            if now >= next_frame {
                next_frame = (next_frame + FRAME_TIME).max(now + FRAME_TIME / 2);
                let epoch = control.mic_epoch.load(Ordering::Acquire);
                let microphone = audio.capture(epoch);
                audio.play(&mixer.frame());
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
                        if !control.stop.load(Ordering::Acquire) && control.mic_epoch.load(Ordering::Acquire) == epoch {
                            writer.write(pt, now, stamp, &compressed[..size]).map_err(|_| "Could not send voice audio")?;
                        }
                        continue;
                    }
                }
            }
        }
        let until_network = network_deadline.saturating_duration_since(Instant::now());
        let until_frame = audio.as_ref().map_or(Duration::from_millis(5), |_| next_frame.saturating_duration_since(Instant::now()));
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
            Err(_) => return Err("Could not receive voice packets".into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

struct Mixer {
    decoders: Vec<Decoder>,
    queues: [VecDeque<f32>; SLOTS],
    active: [bool; SLOTS],
}

impl Mixer {
    fn new() -> Result<Self> {
        let decoders = (0..SLOTS)
            .map(|_| Decoder::new(RATE, Channels::Mono))
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| "Could not initialize the voice decoder")?;
        Ok(Self { decoders, queues: std::array::from_fn(|_| VecDeque::with_capacity(FRAME * 3)), active: [false; SLOTS] })
    }

    fn receive(&mut self, slot: usize, data: MediaData) {
        let mut samples = [0.0; RATE as usize * 120 / 1000];
        if let Ok(count) = self.decoders[slot].decode_float(&data.data, &mut samples, false) {
            let queue = &mut self.queues[slot];
            let samples = &samples[count.saturating_sub(FRAME * 3)..count];
            let discard = (queue.len() + samples.len()).saturating_sub(FRAME * 3);
            queue.drain(..discard);
            queue.extend(samples);
        }
    }

    fn frame(&mut self) -> [f32; FRAME] {
        let mut frame = [0.0; FRAME];
        let mut speaking = 0;
        for (queue, active) in self.queues.iter_mut().zip(&mut self.active) {
            *active = queue.len() >= if *active { FRAME } else { FRAME * 2 };
            if *active {
                speaking += 1;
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
