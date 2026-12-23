use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use cpal::{
    Device, FromSample, InputStreamTimestamp, SampleFormat, SizedSample, Stream, StreamInstant, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::api::Result;

mod echo;

pub const RATE: u32 = 48_000;
pub const FRAME: usize = RATE as usize / 50;

pub struct Audio {
    _input: Stream,
    _output: Stream,
    capture: Consumer<(u64, f32)>,
    speaker: Producer<f32>,
    resample_output: Resampler,
    echo: Option<echo::Canceller>,
    fault: Arc<AtomicBool>,
}

impl Audio {
    pub fn start(mic_epoch: Arc<AtomicU64>) -> Result<Self> {
        let host = cpal::default_host();
        let mic = host.default_input_device().ok_or("No microphone available")?;
        let speakers = host.default_output_device().ok_or("No audio output available")?;
        let input = mic.default_input_config().map_err(|_| "Could not read the microphone format")?;
        let output = speakers.default_output_config().map_err(|_| "Could not read the speaker format")?;
        let fault = Arc::new(AtomicBool::new(false));
        let (record, capture) = RingBuffer::new(FRAME * 3);
        let (speaker, play) = RingBuffer::new(output.sample_rate() as usize * 60 / 1000);
        let input_stream = match input.sample_format() {
            SampleFormat::F32 => build_input::<f32>(&mic, &input, record, fault.clone(), mic_epoch),
            SampleFormat::I16 => build_input::<i16>(&mic, &input, record, fault.clone(), mic_epoch),
            SampleFormat::U16 => build_input::<u16>(&mic, &input, record, fault.clone(), mic_epoch),
            SampleFormat::I32 => build_input::<i32>(&mic, &input, record, fault.clone(), mic_epoch),
            _ => return Err("Unsupported microphone sample format".into()),
        }?;
        let (reference, echo) = if std::env::var("CAMPFIRE_VOICE_AEC").as_deref() == Ok("1") {
            let (reference, echo) = echo::pair(output.sample_rate());
            (Some(reference), Some(echo))
        } else {
            (None, None)
        };
        let output_stream = match output.sample_format() {
            SampleFormat::F32 => build_output::<f32>(&speakers, &output, play, reference, fault.clone()),
            SampleFormat::I16 => build_output::<i16>(&speakers, &output, play, reference, fault.clone()),
            SampleFormat::U16 => build_output::<u16>(&speakers, &output, play, reference, fault.clone()),
            SampleFormat::I32 => build_output::<i32>(&speakers, &output, play, reference, fault.clone()),
            _ => return Err("Unsupported speaker sample format".into()),
        }?;
        output_stream.play().map_err(|_| "Could not start voice playback")?;
        input_stream.play().map_err(|_| "Could not start the microphone")?;
        Ok(Self {
            _input: input_stream,
            _output: output_stream,
            capture,
            speaker,
            echo,
            resample_output: Resampler::new(RATE, output.sample_rate()),
            fault,
        })
    }

    pub fn capture(&mut self, epoch: u64) -> [f32; FRAME] {
        let mut frame = capture_frame(&mut self.capture, epoch);
        if let Some(echo) = &mut self.echo {
            echo.process(epoch, &mut frame);
        }
        frame
    }

    pub fn play(&mut self, frame: &[f32]) {
        for sample in frame {
            self.resample_output.push(*sample, |sample| {
                let _ = self.speaker.push(sample);
            });
        }
    }

    pub fn failed(&self) -> bool {
        self.fault.load(Ordering::Acquire)
    }
}

fn capture_frame(capture: &mut Consumer<(u64, f32)>, epoch: u64) -> [f32; FRAME] {
    let mut frame = [0.0; FRAME];
    let buffered = capture.slots();
    let skip = buffered.saturating_sub(FRAME * 2);
    let mut samples = frame.iter_mut();
    for index in 0..buffered {
        let Ok((captured_epoch, sample)) = capture.pop() else { break };
        if epoch.is_multiple_of(2) && captured_epoch == epoch && index >= skip {
            let Some(target) = samples.next() else { break };
            *target = sample;
            if samples.len() == 0 {
                break;
            }
        }
    }
    frame
}

#[derive(Default)]
struct CaptureGate {
    epoch: u64,
    not_before: Option<StreamInstant>,
}

impl CaptureGate {
    fn accepts(&mut self, epoch: u64, timestamp: InputStreamTimestamp) -> bool {
        if self.epoch != epoch {
            self.epoch = epoch;
            // require buffers captured after the device callback observed the transition
            self.not_before = Some(timestamp.callback);
            return false;
        }
        epoch.is_multiple_of(2) && self.not_before.is_none_or(|cutoff| timestamp.capture >= cutoff)
    }
}

fn build_input<T: SizedSample>(
    device: &Device,
    config: &SupportedStreamConfig,
    mut record: Producer<(u64, f32)>,
    fault: Arc<AtomicBool>,
    mic_epoch: Arc<AtomicU64>,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels());
    let input_rate = config.sample_rate();
    let mut resample = Resampler::new(input_rate, RATE);
    let mut gate = CaptureGate::default();
    device
        .build_input_stream(
            config.config(),
            move |input: &[T], info| {
                let epoch = mic_epoch.load(Ordering::Acquire);
                if gate.epoch != epoch {
                    resample = Resampler::new(input_rate, RATE);
                }
                if !gate.accepts(epoch, info.timestamp()) {
                    return;
                }
                for frame in input.chunks_exact(channels) {
                    let sample = frame.iter().map(|sample| sample.to_sample::<f32>()).sum::<f32>() / channels as f32;
                    resample.push(sample, |sample| {
                        let _ = record.push((epoch, sample));
                    });
                }
            },
            move |_| fault.store(true, Ordering::Release),
            None,
        )
        .map_err(|_| "Could not open the microphone; check system permissions".into())
}

fn build_output<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: &SupportedStreamConfig,
    mut play: Consumer<f32>,
    mut reference: Option<echo::Reference>,
    fault: Arc<AtomicBool>,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels());
    let cushion = config.sample_rate() as usize / 50;
    device
        .build_output_stream(
            config.config(),
            move |output: &mut [T], _| {
                fill_output(&mut play, output, channels, cushion);
                if let Some(reference) = &mut reference {
                    reference.record(output, channels);
                }
            },
            move |_| fault.store(true, Ordering::Release),
            None,
        )
        .map_err(|_| "Could not open the voice output device".into())
}

fn fill_output<T: SizedSample + FromSample<f32>>(play: &mut Consumer<f32>, output: &mut [T], channels: usize, cushion: usize) {
    // keep the current callback's demand plus one frame, not the whole burst backlog
    let discard = play.slots().saturating_sub(output.len() / channels + cushion);
    if discard != 0
        && let Ok(chunk) = play.read_chunk(discard)
    {
        chunk.commit_all();
    }
    for frame in output.chunks_exact_mut(channels) {
        frame.fill(T::from_sample(play.pop().unwrap_or_default()));
    }
}

struct Resampler {
    input_rate: u64,
    output_rate: u64,
    phase: u64,
    previous: Option<f32>,
}

impl Resampler {
    fn new(input_rate: u32, output_rate: u32) -> Self {
        Self { input_rate: u64::from(input_rate.max(1)), output_rate: u64::from(output_rate.max(1)), phase: 0, previous: None }
    }

    fn push(&mut self, sample: f32, mut emit: impl FnMut(f32)) {
        if self.input_rate == self.output_rate {
            emit(sample);
        } else if let Some(previous) = self.previous.replace(sample) {
            while self.phase < self.output_rate {
                let fraction = self.phase as f32 / self.output_rate as f32;
                emit(previous + (sample - previous) * fraction);
                self.phase += self.input_rate;
            }
            self.phase -= self.output_rate;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_callback_trims_backlog_at_device_rate_and_fills_underrun_with_silence() {
        let cushion = 44_100 / 50;
        let (mut speaker, mut play) = RingBuffer::new(cushion * 3);
        for value in [0.25, 0.5, 0.75] {
            for _ in 0..cushion {
                speaker.push(value).unwrap();
            }
        }
        let mut output = vec![1.0; cushion * 2];
        fill_output(&mut play, &mut output, 2, cushion);
        assert!(output.iter().all(|sample| *sample == 0.5));
        assert_eq!(play.slots(), cushion);
        println!("44.1 kHz stereo callback first after 60ms burst={}, remaining={} samples", output[0], play.slots());
        fill_output(&mut play, &mut output, 2, cushion);
        assert!(output.iter().all(|sample| *sample == 0.75));
        fill_output(&mut play, &mut output, 2, cushion);
        assert!(output.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn capture_gate_rejects_all_device_buffers_older_than_unmute() {
        let instant = StreamInstant::from_nanos;
        let timestamp = |callback, capture| InputStreamTimestamp { callback: instant(callback), capture: instant(capture) };
        let mut gate = CaptureGate::default();
        assert!(gate.accepts(0, timestamp(3, 1)));
        assert!(!gate.accepts(1, timestamp(6, 2)));
        assert!(!gate.accepts(1, timestamp(8, 7)));
        assert!(!gate.accepts(2, timestamp(10, 7)));
        assert!(!gate.accepts(2, timestamp(11, 8)));
        assert!(!gate.accepts(2, timestamp(12, 9)));
        assert!(gate.accepts(2, timestamp(13, 10)));
    }

    #[test]
    fn stalled_transport_discards_the_full_capture_ring_without_changing_mute() {
        use super::super::{Control, FRAME_TIME, capture_epoch};

        let control = Control::default();
        assert_eq!(capture_epoch(&control, FRAME_TIME * 4), 3);
        control.mic_epoch.store(4, Ordering::Release);
        let (mut record, mut capture) = RingBuffer::new(FRAME * 3);
        for _ in 0..FRAME * 3 {
            record.push((4, 0.9)).unwrap();
        }
        assert!(record.push((4, 0.2)).is_err());
        let epoch = capture_epoch(&control, FRAME_TIME * 4);
        assert_eq!(epoch, 6);
        assert_eq!(capture_frame(&mut capture, epoch), [0.0; FRAME]);
        record.push((epoch, 0.2)).unwrap();
        assert_eq!(capture_frame(&mut capture, capture_epoch(&control, FRAME_TIME / 2))[0], 0.2);
    }

    #[test]
    fn capture_does_not_send_samples_from_before_or_during_mute() {
        let (mut record, mut capture) = RingBuffer::new(8);
        record.push((0, 0.9)).unwrap();
        assert_eq!(capture_frame(&mut capture, 1), [0.0; FRAME]);
        record.push((0, 0.9)).unwrap();
        record.push((1, 0.8)).unwrap();
        record.push((2, 0.2)).unwrap();
        let frame = capture_frame(&mut capture, 2);
        assert_eq!(frame[0], 0.2);
        assert!(frame[1..].iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn resampling_preserves_duration_and_interpolates_across_samples() {
        let mut resample = Resampler::new(44_100, RATE);
        let mut output = Vec::new();
        for i in 0..=441 {
            resample.push(i as f32 / 441.0, |sample| output.push(sample));
        }
        assert_eq!(output.len(), 480);
        assert!((output[240] - 0.5).abs() < 0.0001);
    }
}
