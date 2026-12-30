use crate::ai::{normalize, Transcript};
use std::ffi::{c_char, CString};

static VAD: &[u8] = include_bytes!("../../.tools/silero.bin");
static TINY: &[u8] = include_bytes!("../../.tools/tiny.bin");
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    Tiny,
    English,
    Multilingual,
    Parakeet,
}
impl Model {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Tiny => TINY,
            Self::English => include_bytes!("../../.tools/base.en.bin"),
            Self::Multilingual => include_bytes!("../../.tools/base.bin"),
            Self::Parakeet => &[],
        }
    }
}
thread_local! {static SELECTED:std::cell::Cell<Model>=const{std::cell::Cell::new(Model::Tiny)};}
pub fn select(model: Model) {
    if SELECTED.replace(model) != model {
        warm(false);
    }
}
extern "C" {
    fn configure_gpu(dir: *const c_char) -> bool;
    fn warm_whisper(model: *const u8, size: usize);
    fn speech_frames(
        model: *const u8,
        size: usize,
        pcm: *const f32,
        n: i32,
        reset: bool,
        out: *mut f32,
    ) -> i32;
    fn transcribe(
        model: *const u8,
        size: usize,
        pcm: *const f32,
        n: i32,
        prompt: *const c_char,
        out: *mut u8,
        capacity: usize,
        abort: extern "C" fn(*const AtomicBool) -> bool,
        data: *const AtomicBool,
    ) -> i32;
}
pub fn warm(enabled: bool) {
    if enabled {
        #[cfg(test)]
        let dir = std::path::Path::new(env!("WINFLOW_TEST_EDITOR"))
            .parent()
            .unwrap()
            .join("cuda");
        #[cfg(not(test))]
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .join("cuda");
        if dir.is_dir()
            && std::env::var_os("WINFLOW_CUDA").as_deref() == Some(std::ffi::OsStr::new("1"))
        {
            let path = CString::new(dir.to_string_lossy().as_bytes()).unwrap();
            let _gpu = unsafe { configure_gpu(path.as_ptr()) };
            #[cfg(test)]
            println!("CUDA enabled: {_gpu}");
        }
    }
    let weights = SELECTED.get().bytes();
    unsafe {
        warm_whisper(
            if enabled {
                weights.as_ptr()
            } else {
                std::ptr::null()
            },
            weights.len(),
        )
    }
}
use std::sync::atomic::{AtomicBool, Ordering};
#[derive(Default)]
pub struct Detector {
    processed: usize,
    first: Option<usize>,
    last: usize,
    voiced: usize,
}
impl Detector {
    // One recording per capture thread. Reset the thread-local Silero state on the first frame.
    pub fn scan(&mut self, samples: &[f32], finished: bool) -> Result<(), String> {
        let end = if finished {
            samples.len()
        } else {
            samples.len() / 512 * 512
        };
        if end <= self.processed {
            return Ok(());
        }
        let chunk = &samples[self.processed..end];
        let mut probs = vec![0.; chunk.len().div_ceil(512)];
        let count = unsafe {
            speech_frames(
                VAD.as_ptr(),
                VAD.len(),
                chunk.as_ptr(),
                chunk.len() as i32,
                self.processed == 0,
                probs.as_mut_ptr(),
            )
        };
        if count != probs.len() as i32 {
            return Err("Silero could not process the recording.".into());
        }
        for (i, prob) in probs.iter().enumerate() {
            let start = self.processed + i * 512;
            if *prob >= 0.5 {
                self.first.get_or_insert(start);
                self.last = end.min(start + 512);
                self.voiced += self.last - start;
            } else if *prob >= 0.30 && self.first.is_some() && start <= self.last + 1024 {
                // Keep weak sounds next to confirmed speech without counting them
                // toward the minimum voiced duration.
                self.last = end.min(start + 512);
            }
        }
        self.processed = end;
        Ok(())
    }
    pub fn bounds(&self) -> Option<std::ops::Range<usize>> {
        if self.voiced < 4000 {
            return None;
        }
        Some(self.first?.saturating_sub(6400)..self.processed.min(self.last + 3200))
    }
    pub fn paused(&self) -> bool {
        self.processed >= self.last + 3200
    }
}
#[cfg(test)]
fn speech(wav: &[u8]) -> Result<Vec<f32>, String> {
    let mut reader = hound::WavReader::new(wav).unwrap();
    let samples: Vec<_> = reader
        .samples::<i16>()
        .map(|v| v.unwrap() as f32 / 32768.)
        .collect();
    let mut detector = Detector::default();
    detector.scan(&samples, true)?;
    Ok(samples[detector.bounds().ok_or("No sustained speech detected.")?].to_vec())
}
extern "C" fn aborted(flag: *const AtomicBool) -> bool {
    // The synchronous native call never retains this pointer.
    unsafe { (*flag).load(Ordering::Relaxed) }
}
#[cfg(test)]
fn run(pcm: &[f32], dictionary: &str) -> Result<Transcript, String> {
    decode(pcm, dictionary, &AtomicBool::new(false))
}
pub fn decode(pcm: &[f32], dictionary: &str, cancel: &AtomicBool) -> Result<Transcript, String> {
    let prompt = CString::new(dictionary).map_err(|_| "Invalid vocabulary.")?;
    let mut buf = vec![0; 8001];
    let weights = SELECTED.get().bytes();
    let len = unsafe {
        transcribe(
            weights.as_ptr(),
            weights.len(),
            pcm.as_ptr(),
            pcm.len() as i32,
            prompt.as_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            aborted,
            cancel,
        )
    };
    if len < 0 {
        return Err("Local Whisper inference failed.".into());
    }
    buf.truncate(len as usize);
    let raw = String::from_utf8(buf).map_err(|_| "Invalid transcription.")?;
    Ok(Transcript {
        text: normalize(&raw)?,
        raw_fallback: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_silence() {
        let silent = crate::audio::encode(&[0.; 16000], 16000).unwrap();
        assert_eq!(
            speech(&silent).unwrap_err(),
            "No sustained speech detected."
        );
    }
    #[test]
    fn recognizes_sample_offline() {
        let clip = include_bytes!("../../.tools/whisper.cpp-1.9.6/samples/jfk.wav");
        let pcm = speech(clip).unwrap();
        let now = std::time::Instant::now();
        let text = run(&pcm, "").unwrap().text.to_lowercase();
        println!("Tiny took {:?} for {} ms", now.elapsed(), pcm.len() / 16);
        assert!(text.contains("country"), "{text}");
        let short = crate::audio::encode(&pcm[..48000], 16000).unwrap();
        let start = std::time::Instant::now();
        let short_pcm = speech(&short).unwrap();
        let short_text = run(&short_pcm, "").unwrap().text;
        println!(
            "Warm Silero + Whisper on 3s: {:?}, {short_text}",
            start.elapsed()
        );
        assert!(short_text.to_lowercase().contains("american"));
        assert!(
            short_text.split_whitespace().count() < 15,
            "repeated short clip"
        );
        warm(false);
    }
}
