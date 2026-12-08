use std::f32::consts::TAU;

use super::*;

struct Tone {
    own: [f32; FRAME],
    expected: [f32; FRAME],
    quadrature: [f32; FRAME],
    heard_peer: Arc<AtomicBool>,
}

impl Tone {
    fn new(own: f32, other: f32, heard_peer: Arc<AtomicBool>) -> Self {
        let tone = |hz: f32| std::array::from_fn(|i| (i as f32 * hz * TAU / RATE as f32).sin() * 0.4);
        let quadrature = std::array::from_fn(|i| (i as f32 * other * TAU / RATE as f32).cos() * 0.4);
        Self { own: tone(own), expected: tone(other), quadrature, heard_peer }
    }
}

impl VoiceAudio for Tone {
    fn capture(&mut self, epoch: u64) -> [f32; FRAME] {
        if epoch.is_multiple_of(2) { self.own } else { [0.0; FRAME] }
    }

    fn play(&mut self, frame: &[f32]) {
        // compare frequency energy independent of the decoder's phase delay
        let sine: f32 = frame.iter().zip(&self.expected).map(|(audio, expected)| audio * expected).sum();
        let cosine: f32 = frame.iter().zip(&self.quadrature).map(|(audio, expected)| audio * expected).sum();
        if sine.hypot(cosine) > 15.0 {
            self.heard_peer.store(true, Ordering::Release);
        }
    }

    fn failed(&self) -> bool {
        false
    }
}

#[test]
#[ignore = "requires a loopback Campfire backend with two test users and a voice-enabled room"]
fn exchanges_opus_between_two_desktop_clients_and_leaves() {
    let (room, apis) = crate::api::fixture();
    let controls = [Control::default(), Control::default()];
    let heard = [Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false))];
    let notifications = Notifications::default();
    thread::scope(|scope| {
        let endpoints = [500.0, 1000.0];
        let calls = std::array::from_fn::<_, 2, _>(|index| {
            let (api, control, notifications) = (&apis[index], &controls[index], &notifications);
            let audio = Tone::new(endpoints[index], endpoints[1 - index], heard[index].clone());
            scope.spawn(move || run(api, room, control, notifications, || Ok(audio)))
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        while !heard.iter().all(|heard| heard.load(Ordering::Acquire)) && Instant::now() < deadline {
            if calls.iter().any(|call| call.is_finished()) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        controls.iter().for_each(|control| control.stop.store(true, Ordering::Release));
        for call in calls {
            call.join().unwrap().unwrap();
        }
    });
    assert!(heard.iter().all(|heard| heard.load(Ordering::Acquire)), "both calls must receive the other client's Opus audio");
    assert!(apis[0].voice_status(room).unwrap().participants.is_empty());
}
