use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use cpal::{
    Device, FromSample, SampleFormat, SizedSample, Stream, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::api::Result;

pub const RATE: u32 = 48_000;
pub const FRAME: usize = RATE as usize / 50;

pub struct Audio {
    _input: Stream,
    _output: Stream,
    capture: Consumer<(u64, f32)>,
    speaker: Producer<f32>,
    resample_output: Resampler,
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
        let output_stream = match output.sample_format() {
            SampleFormat::F32 => build_output::<f32>(&speakers, &output, play, fault.clone()),
            SampleFormat::I16 => build_output::<i16>(&speakers, &output, play, fault.clone()),
            SampleFormat::U16 => build_output::<u16>(&speakers, &output, play, fault.clone()),
            SampleFormat::I32 => build_output::<i32>(&speakers, &output, play, fault.clone()),
            _ => return Err("Unsupported speaker sample format".into()),
        }?;
        output_stream.play().map_err(|_| "Could not start voice playback")?;
        input_stream.play().map_err(|_| "Could not start the microphone")?;
        Ok(Self {
            _input: input_stream,
            _output: output_stream,
            capture,
            speaker,
            resample_output: Resampler::new(RATE, output.sample_rate()),
            fault,
        })
    }

    pub fn capture(&mut self, epoch: u64) -> [f32; FRAME] {
        capture_frame(&mut self.capture, epoch)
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
    let mut previous_epoch = 0;
    device
        .build_input_stream(
            config.config(),
            move |input: &[T], _| {
                let epoch = mic_epoch.load(Ordering::Acquire);
                if previous_epoch != epoch {
                    previous_epoch = epoch;
                    resample = Resampler::new(input_rate, RATE);
                    // the device block may straddle the mute boundary
                    return;
                }
                if !epoch.is_multiple_of(2) {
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
    fault: Arc<AtomicBool>,
) -> Result<Stream> {
    let channels = usize::from(config.channels());
    device
        .build_output_stream(
            config.config(),
            move |output: &mut [T], _| {
                for frame in output.chunks_exact_mut(channels) {
                    frame.fill(T::from_sample(play.pop().unwrap_or_default()));
                }
            },
            move |_| fault.store(true, Ordering::Release),
            None,
        )
        .map_err(|_| "Could not open the voice output device".into())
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
