use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use std::fs::File;
use std::io::BufWriter;
use std::sync::{Arc, Mutex};

/// Push a freshly measured RMS level into the shared slot, with light smoothing.
///
/// Raw per-callback RMS jumps around a lot (a single syllable can swing it 5x),
/// which would make voice-activity detection chatter. An exponential moving
/// average keeps attack fast enough to catch speech onset while ignoring the
/// single-frame spikes of a room's noise floor.
fn publish_level(level: &Arc<Mutex<f32>>, rms: f32) {
    let rms = rms.clamp(0.0, 1.0);
    let mut cur = level.lock().unwrap();
    // 0.55 new / 0.45 old: responsive, but still damps one-frame spikes
    *cur = *cur * 0.45 + rms * 0.55;
}

pub struct Recorder {
    stream: Option<Stream>,
    samples: Arc<Mutex<Vec<i16>>>,
    sample_rate: u32,
    is_recording: Arc<Mutex<bool>>,
    /// Live RMS level (0..1) of the most recent audio callback, updated by the
    /// cpal thread. Voice-activity detection polls this to know when the user
    /// has started or stopped speaking.
    level: Arc<Mutex<f32>>,
    /// Index into `samples` where the current utterance begins, set by
    /// `begin_utterance`. Everything before it was captured while idle and acts
    /// as pre-roll, so the onset hold never clips the first syllable.
    utterance_start: Arc<Mutex<usize>>,
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            stream: None,
            samples: Arc::new(Mutex::new(Vec::new())),
            sample_rate: 16000,
            is_recording: Arc::new(Mutex::new(false)),
            level: Arc::new(Mutex::new(0.0)),
            utterance_start: Arc::new(Mutex::new(0)),
        }
    }

    /// Start the always-on capture stream used by hands-free mode. Unlike
    /// `start`, this does NOT clear the buffer; call `begin_utterance` right
    /// after the VAD fires so the preceding audio is kept as pre-roll.
    pub fn start_monitor(&mut self) -> Result<(), String> {
        if self.stream.is_some() {
            return Ok(());
        }
        // Keep at most ~2 s of idle audio so memory stays bounded
        let keep = (self.sample_rate as usize).saturating_mul(2).max(16000);
        let mut s = self.samples.lock().unwrap();
        if s.len() > keep {
            let excess = s.len() - keep;
            s.drain(..excess);
        }
        drop(s);
        self.start()
    }

    /// Mark where the real utterance starts, keeping up to `pre_roll_secs` of
    /// already-buffered audio in front of it.
    pub fn begin_utterance(&self, pre_roll_secs: f32) {
        let total = self.samples.lock().unwrap().len();
        let keep = (pre_roll_secs * self.sample_rate as f32) as usize;
        *self.utterance_start.lock().unwrap() = total.saturating_sub(keep);
    }

    /// Current input loudness, 0.0 (silence) ..= 1.0 (clipping).
    pub fn level(&self) -> f32 {
        *self.level.lock().unwrap()
    }

    pub fn is_recording(&self) -> bool {
        *self.is_recording.lock().unwrap()
    }

    pub fn start(&mut self) -> Result<(), String> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or("No input device found")?;

        let config = device
            .default_input_config()
            .map_err(|e| format!("Config error: {}", e))?;

        let sample_rate = config.sample_rate().0;
        self.sample_rate = sample_rate;
        let channels = config.channels() as usize;
        let sample_format = config.sample_format();

        let samples = self.samples.clone();
        let _is_recording = self.is_recording.clone();
        let level = self.level.clone();

        *self.samples.lock().unwrap() = Vec::new();
        *self.is_recording.lock().unwrap() = true;
        *self.level.lock().unwrap() = 0.0;

        let err_fn = |err: cpal::StreamError| {
            eprintln!("Stream error: {}", err);
        };

        let stream = match sample_format {
            SampleFormat::F32 => {
                let samples = samples.clone();
                let level = level.clone();
                device.build_input_stream(
                    &config.into(),
                    move |data: &[f32], _: &cpal::InputCallbackInfo| {
                        let mut sum_sq = 0.0f64;
                        let mut n = 0usize;
                        let mut s = samples.lock().unwrap();
                        for frame in data.chunks(channels) {
                            let mono = frame.iter().sum::<f32>() / channels as f32;
                            sum_sq += (mono as f64) * (mono as f64);
                            n += 1;
                            s.push((mono * i16::MAX as f32) as i16);
                        }
                        if n > 0 {
                            publish_level(&level, (sum_sq / n as f64).sqrt() as f32);
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::I16 => {
                let samples = samples.clone();
                let level = level.clone();
                device.build_input_stream(
                    &config.into(),
                    move |data: &[i16], _: &cpal::InputCallbackInfo| {
                        let mut sum_sq = 0.0f64;
                        let mut n = 0usize;
                        let mut s = samples.lock().unwrap();
                        for frame in data.chunks(channels) {
                            let mono = frame.iter().map(|&x| x as i32).sum::<i32>() / channels as i32;
                            let f = mono as f64 / i16::MAX as f64;
                            sum_sq += f * f;
                            n += 1;
                            s.push(mono as i16);
                        }
                        if n > 0 {
                            publish_level(&level, (sum_sq / n as f64).sqrt() as f32);
                        }
                    },
                    err_fn,
                    None,
                )
            }
            SampleFormat::U16 => {
                let samples = samples.clone();
                let level = level.clone();
                device.build_input_stream(
                    &config.into(),
                    move |data: &[u16], _: &cpal::InputCallbackInfo| {
                        let mut sum_sq = 0.0f64;
                        let mut n = 0usize;
                        let mut s = samples.lock().unwrap();
                        for frame in data.chunks(channels) {
                            let mono = frame.iter().map(|&x| x as i32).sum::<i32>() / channels as i32;
                            let f = (mono - 32768) as f64 / i16::MAX as f64;
                            sum_sq += f * f;
                            n += 1;
                            s.push((mono - 32768) as i16);
                        }
                        if n > 0 {
                            publish_level(&level, (sum_sq / n as f64).sqrt() as f32);
                        }
                    },
                    err_fn,
                    None,
                )
            }
            _ => return Err("Unsupported sample format".to_string()),
        }
        .map_err(|e| format!("Build stream error: {}", e))?;

        stream.play().map_err(|e| format!("Play error: {}", e))?;
        self.stream = Some(stream);
        Ok(())
    }

    /// Slice out the current utterance and write it to a WAV file, leaving the
    /// capture stream running. Used by hands-free mode, where the monitor stays
    /// open so the next turn already has pre-roll buffered.
    pub fn take_utterance(&mut self) -> Option<String> {
        // The buffer may hold idle pre-roll ahead of the utterance. Only the
        // portion from `utterance_start` onwards belongs to this turn.
        let start = *self.utterance_start.lock().unwrap();
        let samples: Vec<i16> = {
            let all = self.samples.lock().unwrap();
            let s = if start <= all.len() { start } else { 0 };
            all[s..].to_vec()
        };
        *self.utterance_start.lock().unwrap() = 0;

        // Drop consumed audio but keep the last ~2 s so the next turn has
        // pre-roll to draw on.
        let keep = (self.sample_rate as usize).saturating_mul(2).max(16000);
        {
            let mut all = self.samples.lock().unwrap();
            if all.len() > keep {
                let excess = all.len() - keep;
                all.drain(..excess);
            }
        }

        if samples.is_empty() {
            return None;
        }
        self.write_wav(&samples)
    }

    fn write_wav(&self, samples: &[i16]) -> Option<String> {
        let mut path = dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        path.push("pi-agent");
        std::fs::create_dir_all(&path).ok();
        // Unique per turn so a slow worker cannot read a file the next turn
        // overwrites underneath it.
        let stamp = chrono::Local::now().format("%H%M%S%3f");
        path.push(format!("utterance_{}.wav", stamp));

        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: self.sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };

        let file = File::create(&path).ok()?;
        let writer = BufWriter::new(file);
        let mut wav_writer = hound::WavWriter::new(writer, spec).ok()?;
        for &sample in samples {
            wav_writer.write_sample(sample).ok();
        }
        wav_writer.finalize().ok();

        Some(path.to_string_lossy().to_string())
    }

    pub fn stop(&mut self) -> Option<String> {
        *self.is_recording.lock().unwrap() = false;
        self.stream.take(); // Drop stream
        self.take_utterance()
    }
}
