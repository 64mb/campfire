use aec3::{nodes::audio::AudioFormat, pipelines::linear};
use cpal::{FromSample, SizedSample};
use rtrb::{Consumer, Producer, RingBuffer};

use super::{FRAME, RATE, Resampler};

const BLOCK: usize = RATE as usize / 100;

pub(super) struct Reference {
    samples: Producer<f32>,
    resample: Resampler,
}

pub(super) struct Canceller {
    played: Consumer<f32>,
    pipeline: Option<linear::LinearPipeline>,
    epoch: u64,
}

pub(super) fn pair(output_rate: u32) -> (Reference, Canceller) {
    let (samples, played) = RingBuffer::new(FRAME * 3);
    (Reference { samples, resample: Resampler::new(output_rate, RATE) }, Canceller { played, pipeline: None, epoch: 0 })
}

impl Reference {
    // tap the device buffer after backlog trimming, silence insertion and format conversion
    pub(super) fn record<T: SizedSample>(&mut self, output: &[T], channels: usize)
    where
        f32: FromSample<T>,
    {
        for frame in output.chunks_exact(channels) {
            self.resample.push(frame[0].to_sample::<f32>(), |sample| {
                let _ = self.samples.push(sample);
            });
        }
    }
}

impl Canceller {
    pub(super) fn process(&mut self, epoch: u64, frame: &mut [f32; FRAME]) {
        if self.epoch != epoch {
            // even the split/merge filters can retain pre-mute microphone samples
            self.pipeline = None;
            self.epoch = epoch;
        }
        if !epoch.is_multiple_of(2) {
            frame.fill(0.0);
            if let Ok(chunk) = self.played.read_chunk(self.played.slots()) {
                chunk.commit_all();
            }
            return;
        }

        // keep the DSP off both device callbacks and let AEC3 estimate the acoustic delay
        let mut blocks = self.played.slots() / BLOCK;
        for capture in frame.as_chunks_mut::<BLOCK>().0 {
            while blocks > 0 {
                let render: [f32; BLOCK] = std::array::from_fn(|_| self.played.pop().unwrap_or_default());
                blocks -= 1;
                if self.pipeline.is_none() && render.iter().any(|&value| value != 0.0) {
                    let format = AudioFormat::ten_ms(RATE, 1);
                    self.pipeline = linear::builder(format, format)
                        .enable_gain_controller2(false)
                        .enable_noise_suppression(false)
                        .enable_high_pass_filter(false)
                        .enable_post_filter(false)
                        .build()
                        .ok();
                }
                if let Some(pipeline) = &mut self.pipeline
                    && pipeline.handle_render_frame(&render).is_err()
                {
                    self.pipeline = None;
                }
                if blocks <= 1 {
                    break;
                }
            }
            if let Some(pipeline) = &mut self.pipeline {
                let mut output = [0.0; BLOCK];
                if matches!(pipeline.process_capture_frame(capture, &mut output), Ok(true)) && output.iter().all(|v| v.is_finite()) {
                    capture.copy_from_slice(&output);
                } else {
                    self.pipeline = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_tracks_the_device_even_after_drops_and_underruns() {
        let (mut reference, mut echo) = pair(44_100);
        let (mut queue, mut play) = RingBuffer::new(882 * 3);
        for value in [0.25, 0.5, 0.75] {
            for _ in 0..882 {
                queue.push(value).unwrap();
            }
        }
        let mut output = [0i16; 882 * 2];
        for expected in [0.5, 0.75, 0.0] {
            super::super::fill_output(&mut play, &mut output, 2, 882);
            reference.record(&output, 2);
            assert!((FRAME - 2..=FRAME).contains(&echo.played.slots()));
            echo.played.pop().unwrap();
            while let Ok(sample) = echo.played.pop() {
                assert_eq!(sample, expected);
            }
        }
    }

    #[test]
    fn clean_capture_passes_through_and_epoch_changes_clear_filter_memory() {
        let (mut reference, mut echo) = pair(RATE);
        let mut frame = [0.125; FRAME];
        reference.record(&[0.0; FRAME], 1);
        echo.process(0, &mut frame);
        assert_eq!(frame, [0.125; FRAME]);
        reference.record(&[0.25; FRAME], 1);
        echo.process(0, &mut frame);
        assert!(echo.pipeline.is_some());
        echo.process(1, &mut frame);
        assert_eq!(frame, [0.0; FRAME]);
        assert!(echo.pipeline.is_none());
        echo.process(2, &mut frame);
        assert_eq!(frame, [0.0; FRAME]);
    }

    fn noise(mut seed: u32) -> impl FnMut() -> f32 {
        let mut last = 0.0;
        move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            last = 0.94 * last + 0.06 * (seed as i32 as f32 / i32::MAX as f32);
            last
        }
    }

    fn energy(samples: &[f32]) -> f32 {
        samples.iter().map(|x| x * x).sum()
    }

    #[test]
    fn converges_on_delayed_echo_and_preserves_independent_near_end_during_double_talk() {
        let (mut reference, mut echo) = pair(RATE);
        let mut far = noise(27);
        let mut near = noise(391);
        let mut played = vec![0.0; FRAME * 4];
        let mut raw = 0.0;
        let mut residual = 0.0;
        let mut speech = Vec::new();
        let mut processed = Vec::new();
        for index in 0..300 {
            let render: [f32; FRAME] = std::array::from_fn(|_| far());
            reference.record(&render, 1);
            let start = played.len() - 2304;
            played.extend(render);
            let mut mic = std::array::from_fn(|i| {
                let reflected = played[start + i] * 0.5 + played[start + i - 339] * 0.2;
                if index < 200 {
                    reflected
                } else {
                    let local = near();
                    speech.push(local);
                    reflected + local
                }
            });
            let before = energy(&mic);
            echo.process(0, &mut mic);
            if (150..200).contains(&index) {
                raw += before;
                residual += energy(&mic);
            } else if index >= 210 {
                processed.extend(mic);
            }
        }
        let erle = 10.0 * (raw / residual).log10();
        let gain = 10.0 * (energy(&processed) / energy(&speech[FRAME * 10..])).log10();
        // align the internal filter delay using a decimated cross-correlation
        let correlation = (0..FRAME)
            .map(|lag| {
                let local = &speech[FRAME * 10 - lag..speech.len() - lag];
                let mut dot = 0.0;
                let mut norm_x = 0.0;
                let mut norm_y = 0.0;
                for (x, y) in local.iter().zip(&processed).step_by(16) {
                    dot += x * y;
                    norm_x += x * x;
                    norm_y += y * y;
                }
                dot / (norm_x * norm_y).sqrt()
            })
            .fold(0.0, f32::max);
        println!(
            "raw echo energy={raw:.5}, residual={residual:.8}, ERLE={erle:.2} dB, double-talk level relative to local={gain:.2} dB, correlation={correlation:.3}"
        );
        assert!(erle > 10.0);
        assert!(gain.abs() < 6.0 && correlation > 0.7);

        let mut clean = 0.0;
        let mut filtered = 0.0;
        for index in 0..100 {
            reference.record(&[0.0; FRAME], 1);
            let mut mic = std::array::from_fn(|_| near());
            let before = energy(&mic);
            echo.process(0, &mut mic);
            if index >= 50 {
                clean += before;
                filtered += energy(&mic);
            }
        }
        let gain = 10.0 * (filtered / clean).log10();
        println!("local-only level change after playback stops={gain:.2} dB");
        assert!(gain.abs() < 2.0);
    }
}
