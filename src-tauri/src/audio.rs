use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use rubato::{FftFixedIn, Resampler};
pub static LEVEL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
};

pub struct Recording {
    stream: Stream,
    blocks: Receiver<Block>,
    converter: Converter,
    pub failed: Arc<AtomicBool>,
}
#[derive(Clone, Copy)]
struct Block {
    data: [f32; 1024],
    len: usize,
}
fn open<T: SizedSample>(
    device: &cpal::Device,
    config: &StreamConfig,
    samples: SyncSender<Block>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, cpal::BuildStreamError>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let error = failed.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mut energy = 0.;
            for chunk in data.chunks(1024 * channels) {
                let mut block = Block {
                    data: [0.; 1024],
                    len: chunk.len() / channels,
                };
                for (dst, frame) in block.data.iter_mut().zip(chunk.chunks_exact(channels)) {
                    *dst =
                        frame.iter().map(|s| s.to_sample::<f32>()).sum::<f32>() / channels as f32;
                    energy += *dst * *dst;
                }
                if samples.try_send(block).is_err() {
                    failed.store(true, Relaxed);
                    return;
                }
            }
            let rms = (energy / (data.len() / channels).max(1) as f32).sqrt();
            LEVEL.store((rms.sqrt() * 240.).min(100.) as u32, Relaxed);
        },
        move |_| error.store(true, Relaxed),
        None,
    )
}
#[derive(serde::Serialize)]
pub struct Inputs {
    pub default: Option<String>,
    pub devices: Vec<String>,
}

pub fn inputs() -> Result<Inputs, String> {
    let host = cpal::default_host();
    let default = host
        .default_input_device()
        .and_then(|device| device.name().ok());
    let mut names: Vec<_> = host
        .input_devices()
        .map_err(|e| e.to_string())?
        .filter_map(|device| device.name().ok())
        .collect();
    names.sort();
    // CPAL 0.15 exposes Windows names, but no persistent endpoint IDs.
    // Avoid offering an ambiguous setting for identical device names.
    let devices = names
        .iter()
        .enumerate()
        .filter(|(i, name)| {
            (*i == 0 || names[*i - 1] != **name) && names.get(*i + 1) != Some(*name)
        })
        .map(|(_, name)| name.clone())
        .collect();
    Ok(Inputs { default, devices })
}

fn resolve_input(selected: Option<&str>) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    let Some(name) = selected else {
        return host
            .default_input_device()
            .ok_or("No default microphone.".into());
    };
    let mut matches = host
        .input_devices()
        .map_err(|e| e.to_string())?
        .filter(|device| device.name().ok().as_deref() == Some(name));
    match (matches.next(), matches.next()) {
        (Some(device), None) => Ok(device),
        _ => Err(format!(
            "“{name}” is unavailable. Choose another microphone in General."
        )),
    }
}

pub struct Meter {
    _stream: Stream,
    pub level: Arc<std::sync::atomic::AtomicU32>,
    pub failed: Arc<AtomicBool>,
}

pub fn test(selected: Option<&str>) -> Result<Meter, String> {
    let device = resolve_input(selected)?;
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let level = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let failed = Arc::new(AtomicBool::new(false));
    fn meter_stream<T: SizedSample>(
        device: &cpal::Device,
        config: &StreamConfig,
        meter: &MeterState,
    ) -> Result<Stream, cpal::BuildStreamError>
    where
        f32: FromSample<T>,
    {
        let (level, failed) = meter.clone();
        device.build_input_stream(
            config,
            move |data: &[T], _| {
                let rms = (data
                    .iter()
                    .map(|x| x.to_sample::<f32>().powi(2))
                    .sum::<f32>()
                    / data.len().max(1) as f32)
                    .sqrt();
                level.store((rms.sqrt() * 240.).min(100.) as u32, Relaxed);
            },
            move |_| failed.store(true, Relaxed),
            None,
        )
    }
    type MeterState = (Arc<std::sync::atomic::AtomicU32>, Arc<AtomicBool>);
    let meter = (level.clone(), failed.clone());
    let stream = match supported.sample_format() {
        SampleFormat::F32 => meter_stream::<f32>(&device, &config, &meter),
        SampleFormat::I16 => meter_stream::<i16>(&device, &config, &meter),
        SampleFormat::U16 => meter_stream::<u16>(&device, &config, &meter),
        SampleFormat::I32 => meter_stream::<i32>(&device, &config, &meter),
        _ => return Err("Unsupported microphone format.".into()),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Meter {
        _stream: stream,
        level,
        failed,
    })
}

pub fn start(selected: Option<&str>) -> Result<Recording, String> {
    let device = resolve_input(selected)?;
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let rate = config.sample_rate.0;
    let (samples, blocks) = mpsc::sync_channel(256);
    let converter = Converter::new(rate)?;
    let failed = Arc::new(AtomicBool::new(false));
    let stream = match supported.sample_format() {
        SampleFormat::F32 => open::<f32>(&device, &config, samples.clone(), failed.clone()),
        SampleFormat::I16 => open::<i16>(&device, &config, samples.clone(), failed.clone()),
        SampleFormat::U16 => open::<u16>(&device, &config, samples.clone(), failed.clone()),
        SampleFormat::I32 => open::<i32>(&device, &config, samples.clone(), failed.clone()),
        _ => return Err("Unsupported microphone format.".into()),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Recording {
        stream,
        blocks,
        converter,
        failed,
    })
}

impl Recording {
    pub fn drain(&mut self) -> Result<&[f32], String> {
        for block in self.blocks.try_iter() {
            self.converter.push(&block.data[..block.len])?;
        }
        Ok(&self.converter.pcm)
    }
    pub fn finish(mut self) -> Result<Vec<f32>, String> {
        drop(self.stream);
        if self.failed.load(Relaxed) {
            return Err("Recording interrupted.".into());
        }
        for block in self.blocks.try_iter() {
            self.converter.push(&block.data[..block.len])?;
        }
        self.converter.finish()
    }
}
// Feed complete FFT blocks during capture. Only the final block receives zero padding.
pub struct Converter {
    rate: usize,
    fft: Option<FftFixedIn<f32>>,
    pending: Vec<f32>,
    delay: usize,
    count: usize,
    pcm: Vec<f32>,
}
impl Converter {
    pub fn new(rate: u32) -> Result<Self, String> {
        let fft = if rate == 16000 {
            None
        } else {
            Some(FftFixedIn::new(rate as usize, 16000, 1024, 1, 1).map_err(|e| e.to_string())?)
        };
        let delay = fft.as_ref().map_or(0, Resampler::output_delay);
        Ok(Self {
            rate: rate as usize,
            fft,
            pending: Vec::with_capacity(1024),
            delay,
            count: 0,
            pcm: Vec::new(),
        })
    }
    pub fn push(&mut self, mut input: &[f32]) -> Result<(), String> {
        self.count += input.len();
        if self.fft.is_none() {
            self.pcm.extend_from_slice(input);
            return Ok(());
        }
        while !input.is_empty() {
            let n = (1024 - self.pending.len()).min(input.len());
            self.pending.extend_from_slice(&input[..n]);
            input = &input[n..];
            if self.pending.len() == 1024 {
                self.flush()?;
            }
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), String> {
        self.pending.resize(1024, 0.);
        let out = self
            .fft
            .as_mut()
            .unwrap()
            .process(&[self.pending.as_slice()], None)
            .map_err(|e| e.to_string())?;
        let skip = self.delay.min(out[0].len());
        self.delay -= skip;
        self.pcm.extend_from_slice(&out[0][skip..]);
        self.pending.clear();
        Ok(())
    }
    pub fn finish(mut self) -> Result<Vec<f32>, String> {
        let n = self.count * 16000 / self.rate;
        if n < 4000 {
            return Err("Hold the dictation key longer to capture audio.".into());
        }
        while self.pcm.len() < n {
            self.flush()?;
        }
        self.pcm.truncate(n);
        Ok(self.pcm)
    }
}
pub fn encode(input: &[f32], rate: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut converter = Converter::new(rate)?;
    converter.push(input)?;
    let pcm = converter.finish()?;
    let count = pcm.len();
    let mut bytes = Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut bytes,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for value in &pcm[..count] {
        writer.write_sample((value.clamp(-1., 1.) * 32767.).round() as i16)?;
    }
    writer.finalize()?;
    Ok(bytes.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_pitch_and_length() {
        for rate in [16000, 44100, 48000] {
            let tone: Vec<_> = (0..rate)
                .map(|i| (std::f32::consts::TAU * 440. * i as f32 / rate as f32).sin())
                .collect();
            let mut wav = hound::WavReader::new(Cursor::new(encode(&tone, rate).unwrap())).unwrap();
            assert_eq!(
                (
                    wav.spec().channels,
                    wav.spec().sample_rate,
                    wav.spec().bits_per_sample,
                    wav.duration()
                ),
                (1, 16000, 16, 16000)
            );
            let data: Vec<_> = wav.samples::<i16>().map(Result::unwrap).collect();
            let crossings = data.windows(2).filter(|p| p[0] <= 0 && p[1] > 0).count();
            assert!((439..=441).contains(&crossings));
        }
    }
    #[test]
    fn streaming_keeps_partial_blocks_and_tail() {
        let mut c = Converter::new(48000).unwrap();
        let mut pcm = vec![0.; 48000 + 81];
        pcm[48030] = 1.;
        for part in pcm.chunks(480) {
            c.push(part).unwrap();
        }
        let output = c.finish().unwrap();
        assert_eq!(output.len(), 16027);
        assert!(output[16000..].iter().any(|x| x.abs() > 0.1));
    }
    #[test]
    fn rejects_short_taps() {
        assert!(encode(&[0.; 3999], 16000).is_err());
    }
}
