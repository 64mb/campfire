use std::{cell::Cell, f32::consts::TAU};

use super::*;

#[test]
fn playout_starts_immediately_and_bounds_bursts_to_two_frames() {
    let config = rtc_config();
    let now = Instant::now();
    let mut mixer = Mixer::new().unwrap();
    mixer.enqueue(0, &[0.25; FRAME], now);
    let first = mixer.frame(now)[0];
    mixer.enqueue(0, &[0.5; FRAME], now + FRAME_TIME);
    let second = mixer.frame(now + FRAME_TIME)[0];
    let mut burst = Mixer::new().unwrap();
    for value in [0.25, 0.5, 0.75] {
        burst.enqueue(0, &[value; FRAME], now);
    }
    let first_after_burst = burst.frame(now)[0];
    println!(
        "gap timeout={:?} reorder packets={} first tick={first} second tick={second} first after 60ms burst={first_after_burst}",
        config.reordering_timeout_audio(),
        config.reordering_size_audio()
    );
    assert_eq!(config.reordering_timeout_audio(), Some(FRAME_TIME * 2));
    assert_eq!(config.reordering_size_audio(), 3);
    assert_eq!((first, second, first_after_burst), (0.25, 0.5, 0.5));
    assert_eq!(burst.frame(now + FRAME_TIME), [0.75; FRAME]);
}

#[test]
fn early_forty_ms_packet_preserves_the_previous_playout_tick() {
    let mut mixer = Mixer::new().unwrap();
    let now = Instant::now();
    mixer.enqueue(0, &[0.25; FRAME * 2], now);
    assert_eq!(mixer.frame(now + FRAME_TIME / 2), [0.25; FRAME]);
    mixer.enqueue(0, &[0.5; FRAME * 2], now + FRAME_TIME + FRAME_TIME / 3);
    for (tick, value) in [0.25, 0.5, 0.5].into_iter().enumerate() {
        assert_eq!(mixer.frame(now + FRAME_TIME / 2 + FRAME_TIME * (tick as u32 + 1)), [value; FRAME]);
    }
}

#[test]
fn shorter_packet_keeps_the_unplayed_tail_of_a_long_packet() {
    let mut mixer = Mixer::new().unwrap();
    let now = Instant::now();
    mixer.enqueue(0, &[0.25; FRAME * 3], now);
    assert_eq!(mixer.frame(now), [0.25; FRAME]);
    mixer.enqueue(0, &[0.5; FRAME], now + FRAME_TIME);
    for (tick, value) in [0.25, 0.25, 0.5].into_iter().enumerate() {
        assert_eq!(mixer.frame(now + FRAME_TIME * (tick as u32 + 1)), [value; FRAME]);
    }
    for _ in 0..20 {
        mixer.enqueue(1, &[0.5; FRAME * 6], now);
    }
    assert!(mixer.queues[1].len() <= 7 * FRAME);
}

#[test]
fn maximum_packet_followed_by_forty_ms_allows_one_tick_of_scheduling_slack() {
    let mut mixer = Mixer::new().unwrap();
    let now = Instant::now();
    mixer.enqueue(0, &[0.25; FRAME * 6], now);
    assert_eq!(mixer.frame(now + FRAME_TIME), [0.25; FRAME]);
    mixer.enqueue(0, &[0.5; FRAME * 2], now + FRAME_TIME);
    for tick in 1..=7 {
        let expected = if tick <= 5 { 0.25 } else { 0.5 };
        assert_eq!(mixer.frame(now + FRAME_TIME * (tick + 1)), [expected; FRAME]);
    }
}

#[test]
fn one_long_opus_packet_is_not_a_burst_of_late_packets() {
    let mut mixer = Mixer::new().unwrap();
    let now = Instant::now();
    let samples = [[0.25; FRAME], [0.5; FRAME], [0.75; FRAME]].concat();
    mixer.enqueue(0, &samples, now);
    for (tick, value) in [0.25, 0.5, 0.75].into_iter().enumerate() {
        assert_eq!(mixer.frame(now + FRAME_TIME * tick as u32), [value; FRAME]);
    }
}

#[test]
fn playout_does_not_replay_stale_audio_after_a_stall_or_mix_in_an_old_partial_frame() {
    let now = Instant::now();
    let resumed = now + FRAME_TIME * 2;
    let mut mixer = Mixer::new().unwrap();
    mixer.enqueue(0, &[0.25; FRAME], now);
    assert_eq!(mixer.frame(resumed), [0.0; FRAME]);
    mixer.enqueue(0, &[0.25; FRAME / 2], resumed);
    let later = resumed + FRAME_TIME * 2;
    mixer.enqueue(0, &[0.5; FRAME / 2], later);
    assert_eq!(mixer.frame(later), [0.0; FRAME]);
    mixer.enqueue(0, &[0.5; FRAME / 2], later + FRAME_TIME);
    assert_eq!(mixer.frame(later + FRAME_TIME), [0.5; FRAME]);
}

#[test]
fn call_starts_muted_and_cannot_unmute_after_leave() {
    let call = Call { room: 1, control: Arc::new(Control::default()) };
    let notifications = Notifications::default();
    assert!(call.muted());
    call.toggle_mute();
    assert!(call.muted());
    set_status(&call.control, CallStatus::Connected, &notifications);
    call.toggle_mute();
    assert!(!call.muted());
    set_status(&call.control, CallStatus::Connecting, &notifications);
    assert!(call.muted());
    set_status(&call.control, CallStatus::Connected, &notifications);
    assert!(call.muted());
    call.toggle_mute();
    call.leave();
    call.toggle_mute();
    assert!(call.muted());
    set_status(&call.control, CallStatus::Ended(None), &notifications);
    set_status(&call.control, CallStatus::Connected, &notifications);
    assert!(matches!(call.status(), CallStatus::Ended(None)));
}

#[test]
fn microphone_gate_and_track_routing_prevent_local_loopback() {
    let mut audio = Tone::new(500.0, 1000.0, Arc::default());
    assert_eq!(microphone_frame(&mut audio, 1), [0.0; FRAME]);
    assert_eq!(microphone_frame(&mut audio, 2), audio.own);
    let ids = Tracks { microphone: "mic".into(), downlinks: ["a", "b", "c", "d"].map(Mid::from), own_slot: 1 };
    assert_eq!(ids.peer_slot(ids.microphone), None);
    assert_eq!(ids.peer_slot(ids.downlinks[1]), None);
    assert_eq!(ids.peer_slot(ids.downlinks[3]), Some(3));
}

struct TrackedDevice<'a>(&'a Cell<usize>);

impl Drop for TrackedDevice<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn disconnect_drops_devices_and_reconnect_opens_fresh_ones() {
    let now = Instant::now();
    let control = Control::default();
    let opened = Cell::new(0);
    let dropped = Cell::new(0);
    let mut devices = Devices::new(now);
    let start = || {
        opened.set(opened.get() + 1);
        Ok(TrackedDevice(&dropped))
    };
    devices.update(false, now, &control, start).unwrap();
    assert_eq!(opened.get(), 0);
    devices.update(true, now, &control, start).unwrap();
    devices.update(true, now + FRAME_TIME, &control, start).unwrap();
    assert_eq!((opened.get(), dropped.get()), (1, 0));
    let disconnected = now + CONNECT_TIMEOUT;
    devices.update(false, disconnected, &control, start).unwrap();
    assert!(devices.audio.is_none());
    assert_eq!(dropped.get(), 1);
    let reconnected = disconnected + CONNECT_TIMEOUT - FRAME_TIME;
    devices.update(false, reconnected, &control, start).unwrap();
    devices.update(true, reconnected, &control, start).unwrap();
    assert!(devices.audio.is_some());
    assert_eq!(opened.get(), 2);
    let disconnected_again = reconnected + FRAME_TIME;
    devices.update(false, disconnected_again, &control, start).unwrap();
    assert_eq!(dropped.get(), 2);
    assert!(devices.update(false, disconnected_again + CONNECT_TIMEOUT, &control, start).is_err());
}

#[test]
fn leave_during_device_start_drops_the_result_without_reopening() {
    let now = Instant::now();
    let call = Call { room: 1, control: Arc::new(Control::default()) };
    let dropped = Cell::new(0);
    let mut devices = Devices::new(now);
    devices
        .update(true, now, &call.control, || {
            call.leave();
            Ok(TrackedDevice(&dropped))
        })
        .unwrap();
    assert!(devices.audio.is_none());
    assert_eq!(dropped.get(), 1);
    devices.update(true, now + FRAME_TIME, &call.control, || panic!("a leaving call must not reopen audio")).unwrap();
}

struct Tone {
    own: [f32; FRAME],
    expected: [f32; FRAME],
    quadrature: [f32; FRAME],
    own_quadrature: [f32; FRAME],
    heard_peer: Arc<AtomicU64>,
}

impl Tone {
    fn new(own: f32, other: f32, heard_peer: Arc<AtomicU64>) -> Self {
        let tone = |hz: f32| std::array::from_fn(|i| (i as f32 * hz * TAU / RATE as f32).sin() * 0.4);
        let cosine = |hz: f32| std::array::from_fn(|i| (i as f32 * hz * TAU / RATE as f32).cos() * 0.4);
        Self { own: tone(own), expected: tone(other), quadrature: cosine(other), own_quadrature: cosine(own), heard_peer }
    }
}

impl VoiceAudio for Tone {
    fn capture(&mut self, _epoch: u64) -> [f32; FRAME] {
        self.own
    }

    fn play(&mut self, frame: &[f32]) {
        // compare frequency energy independent of the decoder's phase delay
        let dot = |tone: &[f32]| frame.iter().zip(tone).map(|(audio, expected)| audio * expected).sum::<f32>();
        assert!(dot(&self.own).hypot(dot(&self.own_quadrature)) < 15.0, "received our own microphone tone");
        if dot(&self.expected).hypot(dot(&self.quadrature)) > 15.0 {
            self.heard_peer.fetch_add(1, Ordering::Release);
        }
    }

    fn failed(&self) -> bool {
        false
    }
}

#[test]
#[should_panic(expected = "received our own microphone tone")]
fn detects_returned_microphone_mixed_with_remote_audio() {
    let mut tone = Tone::new(500.0, 1000.0, Arc::default());
    let mix: [f32; FRAME] = std::array::from_fn(|i| (tone.own_quadrature[i] + tone.expected[i]) * 0.5);
    tone.play(&mix);
}

#[test]
#[ignore = "requires a loopback Campfire backend with two test users and a voice-enabled room"]
fn exchanges_opus_between_two_desktop_clients_and_leaves() {
    exchange(false);
}

#[test]
#[ignore = "requires a loopback Campfire backend with UDP TURN enabled"]
fn exchanges_opus_over_turn_when_direct_udp_is_blocked() {
    exchange(true);
}

fn exchange(block_direct: bool) {
    let (room, apis) = crate::api::fixture();
    let controls = [(); 2].map(|_| Control { block_direct, ..Control::default() });
    let heard = [Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0))];
    let started = Instant::now();
    let both_heard = || heard.iter().all(|count| count.load(Ordering::Acquire) >= 25);
    let notifications = Notifications::default();
    thread::scope(|scope| {
        let endpoints = [500.0, 1000.0];
        let calls = std::array::from_fn::<_, 2, _>(|index| {
            let (api, control, notifications) = (&apis[index], &controls[index], &notifications);
            let heard_peer = heard[index].clone();
            control.mic_epoch.store(0, Ordering::Release);
            scope.spawn(move || {
                run(api, room, control, notifications, || Ok(Tone::new(endpoints[index], endpoints[1 - index], heard_peer.clone())))
            })
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        while !both_heard() && Instant::now() < deadline {
            if calls.iter().any(|call| call.is_finished()) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        println!("blocked direct={block_direct}, time to 25 remote frames on both ends={:?}", started.elapsed());
        controls.iter().for_each(|control| control.stop.store(true, Ordering::Release));
        for call in calls {
            call.join().unwrap().unwrap();
        }
    });
    assert!(both_heard(), "both calls must receive at least 25 frames of the other client's Opus audio");
    assert!(apis[0].voice_status(room).unwrap().participants.is_empty());
}

#[test]
#[ignore = "requires a loopback Campfire backend with UDP TURN enabled"]
fn silent_udp_paths_time_out_without_opening_the_microphone() {
    let (room, apis) = crate::api::fixture();
    let sink = UdpSocket::bind("127.0.0.1:0").unwrap();
    let control = Control { block_direct: true, turn_destination: Some(sink.local_addr().unwrap()), ..Control::default() };
    let started = Instant::now();
    let error = run(&apis[0], room, &control, &Notifications::default(), || -> Result<Tone> {
        panic!("no media device should start until ICE connects")
    })
    .unwrap_err();
    assert!(error.contains("could not connect over UDP"), "{error}");
    assert!(started.elapsed() < CONNECT_TIMEOUT + Duration::from_secs(5));
    sink.set_nonblocking(true).unwrap();
    assert!(sink.recv_from(&mut [0; 2048]).is_ok(), "the relay must have been tried");
    assert!(apis[0].voice_status(room).unwrap().participants.is_empty());
}
