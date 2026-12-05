use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;
use tracing::warn;

const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Live cross-platform microphone recorder backed by `cpal` (CoreAudio / WASAPI / ALSA).
/// Tracks real-time normalized RMS mic amplitude so the koi pond can emit voice ripples.
pub struct MicRecorder {
    _stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    source_rate: u32,
    mic_level: Arc<AtomicU32>,
}

impl MicRecorder {
    pub fn start(mic_level: Arc<AtomicU32>) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| anyhow!("no default microphone input device available"))?;
        let supported = device
            .default_input_config()
            .context("failed to read default microphone config")?;
        let source_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let sample_format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity(source_rate as usize * 8)));
        let samples_cb = Arc::clone(&samples);
        let level_cb = Arc::clone(&mic_level);

        let err_fn = |err| warn!("cpal input stream error: {err}");

        let stream = match sample_format {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| push_mono(data, channels, &samples_cb, &level_cb),
                err_fn,
                None,
            )?,
            cpal::SampleFormat::I16 => device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    let conv: Vec<f32> = data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                    push_mono(&conv, channels, &samples_cb, &level_cb);
                },
                err_fn,
                None,
            )?,
            cpal::SampleFormat::U16 => device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    let conv: Vec<f32> = data
                        .iter()
                        .map(|&s| (s as f32 / u16::MAX as f32) * 2.0 - 1.0)
                        .collect();
                    push_mono(&conv, channels, &samples_cb, &level_cb);
                },
                err_fn,
                None,
            )?,
            other => return Err(anyhow!("unsupported mic sample format: {other:?}")),
        };

        stream.play().context("failed to start microphone stream")?;
        Ok(Self {
            _stream: stream,
            samples,
            source_rate,
            mic_level,
        })
    }

    /// Stop capturing and encode recorded audio as a 16kHz 16-bit mono PCM WAV buffer.
    pub fn stop_to_wav(self) -> Vec<u8> {
        drop(self._stream);
        self.mic_level.store(0.0f32.to_bits(), Ordering::Relaxed);
        let raw = self.samples.lock().clone();
        let resampled = resample_linear(&raw, self.source_rate, TARGET_SAMPLE_RATE);
        encode_wav_16k_mono(&resampled)
    }
}

fn push_mono(data: &[f32], channels: usize, out: &Arc<Mutex<Vec<f32>>>, level: &Arc<AtomicU32>) {
    let ch = channels.max(1);
    let mut guard = out.lock();
    // Cap recording at ~60 seconds so runaway captures never leak memory
    if guard.len() > 48_000 * 60 {
        return;
    }
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    for frame in data.chunks(ch) {
        let m: f32 = frame.iter().copied().sum::<f32>() / ch as f32;
        guard.push(m);
        sum_sq += m * m;
        count += 1;
    }
    if count > 0 {
        let rms = (sum_sq / count as f32).sqrt();
        let norm = (rms * 6.5).clamp(0.0, 1.0);
        level.store(norm.to_bits(), Ordering::Relaxed);
    }
}

fn resample_linear(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == to_rate || from_rate == 0 {
        return input.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = input[idx.min(input.len() - 1)];
        let b = input[(idx + 1).min(input.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}

pub fn encode_wav_16k_mono(samples: &[f32]) -> Vec<u8> {
    let num_samples = samples.len() as u32;
    let byte_rate = TARGET_SAMPLE_RATE * 2;
    let data_bytes = num_samples * 2;
    let riff_size = 36 + data_bytes;

    let mut wav = Vec::with_capacity((44 + data_bytes) as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&TARGET_SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        wav.extend_from_slice(&clamped.to_le_bytes());
    }
    wav
}

/// Play a gentle, calm 220ms pentatonic water-drop chime via `cpal` (blocking on caller's worker thread).
pub fn play_water_chime(interrupt: &AtomicBool) {
    let sample_rate = 24_000u32;
    let dur_samples = (sample_rate as f32 * 0.22) as usize;
    let mut pcm = Vec::with_capacity(dur_samples);
    for i in 0..dur_samples {
        let t = i as f32 / sample_rate as f32;
        let env = (t * 45.0).min(1.0) * (-t * 14.0).exp();
        // Soft D5 + A5 harmonic (pentatonic bamboo/water droplet)
        let tone = (t * 587.33 * std::f32::consts::TAU).sin() * 0.65
            + (t * 880.0 * std::f32::consts::TAU).sin() * 0.35;
        pcm.push(tone * env * 0.11);
    }
    let _ = play_mono_f32(&pcm, sample_rate, interrupt);
}

/// Decode a standard PCM WAV buffer (16-bit int or 32-bit float) and stream it through `cpal`.
pub fn play_wav_bytes(bytes: &[u8], interrupt: &AtomicBool) -> Result<()> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(anyhow!("not a valid RIFF/WAVE payload"));
    }
    let mut offset = 12usize;
    let mut audio_format = 1u16;
    let mut channels = 1u16;
    let mut sample_rate = 24_000u32;
    let mut bits_per_sample = 16u16;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into()?) as usize;
        let body_start = offset + 8;
        let body_end = (body_start + size).min(bytes.len());
        if id == b"fmt " && body_end - body_start >= 16 {
            audio_format = u16::from_le_bytes(bytes[body_start..body_start + 2].try_into()?);
            channels = u16::from_le_bytes(bytes[body_start + 2..body_start + 4].try_into()?);
            sample_rate = u32::from_le_bytes(bytes[body_start + 4..body_start + 8].try_into()?);
            bits_per_sample = u16::from_le_bytes(bytes[body_start + 14..body_start + 16].try_into()?);
        } else if id == b"data" {
            data_slice = Some(&bytes[body_start..body_end]);
            break;
        }
        offset = body_end + (size % 2);
    }

    let raw = data_slice.ok_or_else(|| anyhow!("WAV missing data chunk"))?;
    let ch = channels.max(1) as usize;
    let mono: Vec<f32> = match (audio_format, bits_per_sample) {
        (1, 16) => raw
            .chunks_exact(2 * ch)
            .map(|frame| {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    let s = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]);
                    acc += s as f32 / i16::MAX as f32;
                }
                acc / ch as f32
            })
            .collect(),
        (3, 32) => raw
            .chunks_exact(4 * ch)
            .map(|frame| {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    let s = f32::from_le_bytes([
                        frame[c * 4],
                        frame[c * 4 + 1],
                        frame[c * 4 + 2],
                        frame[c * 4 + 3],
                    ]);
                    acc += s;
                }
                acc / ch as f32
            })
            .collect(),
        _ => return Err(anyhow!("unsupported WAV format={audio_format} bits={bits_per_sample}")),
    };

    play_mono_f32(&mono, sample_rate, interrupt)
}

/// Play raw 16-bit signed little-endian mono PCM audio directly through `cpal`
/// (used by Gemini 2.5 Flash TTS and ElevenLabs `pcm_24000` responses).
pub fn play_pcm_i16_mono(raw_pcm: &[u8], sample_rate: u32, interrupt: &AtomicBool) -> Result<()> {
    if raw_pcm.len() < 2 {
        return Err(anyhow!("empty PCM audio buffer"));
    }
    let mono: Vec<f32> = raw_pcm
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / i16::MAX as f32)
        .collect();
    play_mono_f32(&mono, sample_rate, interrupt)
}

fn play_mono_f32(mono: &[f32], src_rate: u32, interrupt: &AtomicBool) -> Result<()> {
    if mono.is_empty() || interrupt.load(Ordering::Relaxed) {
        return Ok(());
    }
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| anyhow!("no default audio output device"))?;
    let supported = device.default_output_config()?;
    let dst_rate = supported.sample_rate().0;
    let dst_channels = supported.channels() as usize;
    let fmt = supported.sample_format();
    let cfg: cpal::StreamConfig = supported.into();

    let resampled = resample_linear(mono, src_rate, dst_rate);
    let total_frames = resampled.len();
    let buf = Arc::new(resampled);
    let cursor = Arc::new(AtomicU32::new(0));
    let done = Arc::new(AtomicBool::new(false));

    let buf_cb = Arc::clone(&buf);
    let cur_cb = Arc::clone(&cursor);
    let done_cb = Arc::clone(&done);
    let err_fn = |err| warn!("cpal output stream error: {err}");

    let stream = match fmt {
        cpal::SampleFormat::F32 => device.build_output_stream(
            &cfg,
            move |out: &mut [f32], _| {
                let mut pos = cur_cb.load(Ordering::Relaxed) as usize;
                for frame in out.chunks_mut(dst_channels.max(1)) {
                    let sample = if pos < buf_cb.len() {
                        let v = buf_cb[pos];
                        pos += 1;
                        v
                    } else {
                        done_cb.store(true, Ordering::Relaxed);
                        0.0
                    };
                    for slot in frame.iter_mut() {
                        *slot = sample;
                    }
                }
                cur_cb.store(pos as u32, Ordering::Relaxed);
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::I16 => device.build_output_stream(
            &cfg,
            move |out: &mut [i16], _| {
                let mut pos = cur_cb.load(Ordering::Relaxed) as usize;
                for frame in out.chunks_mut(dst_channels.max(1)) {
                    let sample = if pos < buf_cb.len() {
                        let v = (buf_cb[pos].clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        pos += 1;
                        v
                    } else {
                        done_cb.store(true, Ordering::Relaxed);
                        0
                    };
                    for slot in frame.iter_mut() {
                        *slot = sample;
                    }
                }
                cur_cb.store(pos as u32, Ordering::Relaxed);
            },
            err_fn,
            None,
        )?,
        other => return Err(anyhow!("unsupported output sample format: {other:?}")),
    };

    stream.play()?;
    let max_wait_ms = ((total_frames as u64 * 1000) / dst_rate.max(1) as u64) + 250;
    let mut waited = 0u64;
    while !done.load(Ordering::Relaxed) && !interrupt.load(Ordering::Relaxed) && waited < max_wait_ms {
        std::thread::sleep(Duration::from_millis(20));
        waited += 20;
    }
    drop(stream);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_wav_header() {
        let wav = encode_wav_16k_mono(&[0.0, 0.5, -0.5, 0.25]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 8);
    }
}
