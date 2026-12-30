//! Local, speculative decoding. Only the capture thread may commit a result.
use crate::{ai::Transcript, editor, local};
use std::{
    ops::Range,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    time::Duration,
};

type Output = Result<Transcript, String>;
pub enum Task {
    Warm(Option<local::Model>, bool),
    Edit {
        draft: Transcript,
        dictionary: String,
        cancel: Arc<AtomicBool>,
        reply: Sender<Output>,
    },
    Decode {
        pcm: Vec<f32>,
        tone: String,
        dictionary: String,
        edit: bool,
        cancel: Arc<AtomicBool>,
        reply: Sender<Output>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn clip() -> Vec<f32> {
        let bytes = include_bytes!("../../.tools/whisper.cpp-1.9.6/samples/jfk.wav");
        hound::WavReader::new(&bytes[..])
            .unwrap()
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.)
            .collect()
    }

    #[test]
    fn later_speech_replaces_draft_and_escape_discards_it() {
        let mut pcm = clip();
        pcm.truncate(48000);
        pcm.extend(vec![0.; 16000]);
        let mut vad = local::Detector::default();
        vad.scan(&pcm, false).unwrap();
        assert!(vad.paused());
        let (tx, rx) = mpsc::channel();
        let mut live = Live::new(tx, "neutral", "");
        live.tick(&pcm, &vad);
        let Task::Decode { reply, cancel, .. } = rx.recv().unwrap() else {
            panic!()
        };
        reply
            .send(Ok(Transcript {
                text: "stale".into(),
                raw_fallback: false,
            }))
            .ok()
            .unwrap();
        assert_eq!(live.tick(&pcm, &vad).as_deref(), Some("stale"));
        pcm.extend_from_slice(&clip()[48000..]);
        vad.scan(&pcm, true).unwrap();
        let bounds = vad.bounds().unwrap();
        let len = bounds.len();
        let join = std::thread::spawn(move || live.finish(&pcm, bounds, || true).unwrap().text);
        let Task::Decode { reply, pcm, .. } = rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!()
        };
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(pcm.len(), len);
        reply
            .send(Ok(Transcript {
                text: "complete".into(),
                raw_fallback: false,
            }))
            .ok()
            .unwrap();
        assert_eq!(join.join().unwrap(), "complete");
        let (tx, rx) = mpsc::channel();
        let mut live = Live::new(tx, "neutral", "");
        live.submit(&pcm, 0..len, true);
        assert!(live.finish(&pcm, 0..len, || false).is_err());
        let Task::Decode { cancel, .. } = rx.recv().unwrap() else {
            panic!()
        };
        assert!(cancel.load(Ordering::Acquire));
    }

    #[test]
    fn release_reuses_matching_rolling_transcript_for_edit() {
        let (tx, rx) = mpsc::channel();
        let mut live = Live::new(tx, "neutral", "");
        let pcm = vec![0.; 8000];
        live.submit(&pcm, 0..pcm.len(), false);
        let Task::Decode { reply, .. } = rx.recv().unwrap() else {
            panic!("expected initial transcription")
        };
        let join = std::thread::spawn(move || live.finish(&pcm, 0..pcm.len(), || true));
        reply
            .send(Ok(Transcript {
                text: "she go".into(),
                raw_fallback: false,
            }))
            .ok()
            .unwrap();
        let Task::Edit { draft, reply, .. } = rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("release repeated transcription")
        };
        assert_eq!(draft.text, "she go");
        reply
            .send(Ok(Transcript {
                text: "She goes.".into(),
                raw_fallback: false,
            }))
            .ok()
            .unwrap();
        assert_eq!(join.join().unwrap().unwrap().text, "She goes.");
    }

    #[test]
    fn offline_replay_reuses_completed_edit() {
        let tx = start();
        tx.send(Task::Warm(Some(local::Model::Tiny), true)).unwrap();
        let mut live = Live::new(tx.clone(), "neutral", "");
        let mut vad = local::Detector::default();
        let mut pcm = clip();
        pcm.truncate(48000);
        pcm.extend(vec![0.; 16000 * 8]);
        let start = Instant::now();
        let mut finished = None;
        for n in (800..pcm.len()).step_by(800) {
            std::thread::sleep(
                (start + Duration::from_millis((n / 16) as u64))
                    .saturating_duration_since(Instant::now()),
            );
            vad.scan(&pcm[..n], false).unwrap();
            if let Some(text) = live.tick(&pcm[..n], &vad) {
                println!("Preview {:?}: {text}", start.elapsed());
                if live.ready(&vad) {
                    finished = Some(n);
                    break;
                }
            }
        }
        let end = finished.expect("No corrected preview before release") + 137;
        let release = Instant::now();
        vad.scan(&pcm[..end], true).unwrap();
        let draft = live.draft.as_ref().unwrap();
        assert_eq!(vad.bounds().unwrap(), draft.bounds);
        let result = live
            .finish(&pcm[..end], vad.bounds().unwrap(), || true)
            .unwrap();
        println!(
            "Release to final transcript {:?}, review={}",
            release.elapsed(),
            result.raw_fallback
        );
        assert!(result.text.to_lowercase().contains("american"));
        // A key-up during a partial decode must preempt it and include the new ending.
        let pcm = clip();
        let mut live = Live::new(tx.clone(), "raw", "");
        live.submit(&pcm, 0..48000, false);
        std::thread::sleep(Duration::from_millis(100));
        let release = Instant::now();
        let final_text = live.finish(&pcm, 0..pcm.len(), || true).unwrap().text;
        println!(
            "Immediate release with new speech, full ASR {:?}",
            release.elapsed()
        );
        assert!(
            final_text.to_lowercase().contains("country"),
            "{final_text}"
        );
        tx.send(Task::Warm(None, false)).unwrap();
    }
}
fn correct(mut draft: Transcript, dictionary: &str, valid: impl Fn() -> bool) -> Transcript {
    match editor::edit(&draft.text, dictionary, valid) {
        Some(text) => draft.text = text,
        None => draft.raw_fallback = true,
    }
    draft
}

pub fn start() -> Sender<Task> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(task) = rx.recv() {
            match task {
                Task::Warm(speech, editing) => {
                    editor::warm(editing);
                    if let Some(model) = speech {
                        local::select(model);
                    }
                    local::warm(speech.is_some());
                }
                Task::Edit {
                    draft,
                    dictionary,
                    cancel,
                    reply,
                } => {
                    let valid = || !cancel.load(Ordering::Acquire);
                    if valid() {
                        let result = correct(draft, &dictionary, valid);
                        if valid() {
                            let _ = reply.send(Ok(result));
                        }
                    }
                }
                Task::Decode {
                    pcm,
                    tone,
                    dictionary,
                    edit,
                    cancel,
                    reply,
                } => {
                    let valid = || !cancel.load(Ordering::Acquire);
                    if !valid() {
                        continue;
                    }
                    let result = local::decode(&pcm, &dictionary, &cancel).map(|mut result| {
                        if edit && valid() && tone != "raw" {
                            result = correct(result, &dictionary, valid);
                        }
                        result
                    });
                    if valid() {
                        let _ = reply.send(result);
                    }
                }
            }
        }
    });
    tx
}

struct Draft {
    bounds: Range<usize>,
    edited: bool,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Output>,
    ready: Option<Output>,
}
impl Drop for Draft {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Draft {
    fn wait(&mut self, valid: impl Fn() -> bool) -> Output {
        while valid() {
            if let Some(result) = self.ready.take() {
                return result;
            }
            match self.rx.recv_timeout(Duration::from_millis(20)) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Local transcription stopped.".into())
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        Err("Canceled.".into())
    }
}

pub struct Live {
    tx: Sender<Task>,
    tone: String,
    dictionary: String,
    draft: Option<Draft>,
}
impl Live {
    pub fn edit_final(mut self, text: String, valid: impl Fn() -> bool) -> Output {
        let draft = Transcript {
            text: crate::ai::normalize(&text)?,
            raw_fallback: false,
        };
        if self.tone == "raw" {
            return Ok(draft);
        }
        self.edit_draft(0..0, draft);
        self.draft.take().unwrap().wait(valid)
    }
    pub fn ready(&self, detector: &local::Detector) -> bool {
        detector.paused()
            && self.draft.as_ref().is_some_and(|d| {
                d.edited
                    && Some(d.bounds.clone()) == detector.bounds()
                    && matches!(&d.ready, Some(Ok(_)))
            })
    }
    pub fn new(tx: Sender<Task>, tone: &str, dictionary: &str) -> Self {
        Self {
            tx,
            tone: tone.into(),
            dictionary: dictionary.into(),
            draft: None,
        }
    }
    fn submit(&mut self, pcm: &[f32], bounds: Range<usize>, edit: bool) {
        self.draft.take();
        let cancel = Arc::new(AtomicBool::new(false));
        let (reply, rx) = mpsc::channel();
        let task = Task::Decode {
            pcm: pcm[bounds.clone()].to_vec(),
            tone: self.tone.clone(),
            dictionary: self.dictionary.clone(),
            edit,
            cancel: cancel.clone(),
            reply,
        };
        let _ = self.tx.send(task);
        self.draft = Some(Draft {
            bounds,
            edited: edit,
            cancel,
            rx,
            ready: None,
        });
    }
    fn edit_draft(&mut self, bounds: Range<usize>, draft: Transcript) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (reply, rx) = mpsc::channel();
        let _ = self.tx.send(Task::Edit {
            draft,
            dictionary: self.dictionary.clone(),
            cancel: cancel.clone(),
            reply,
        });
        self.draft = Some(Draft {
            bounds,
            edited: true,
            cancel,
            rx,
            ready: None,
        });
    }
    pub fn tick(&mut self, pcm: &[f32], detector: &local::Detector) -> Option<String> {
        let bounds = detector.bounds()?;
        let paused = detector.paused();
        let mut preview = None;
        if let Some(d) = &mut self.draft {
            if d.ready.is_none() {
                if let Ok(result) = d.rx.try_recv() {
                    preview = result.as_ref().ok().map(|r| r.text.clone());
                    d.ready = Some(result);
                }
            }
            if bounds == d.bounds {
                if paused && !d.edited {
                    if let Some(Ok(raw)) = d.ready.take() {
                        if self.tone == "raw" {
                            d.edited = true;
                            d.ready = Some(Ok(raw));
                        } else {
                            self.edit_draft(bounds, raw);
                        }
                    }
                }
                return preview;
            }
            // While speech continues, never queue a backlog of full-utterance passes.
            if !paused && (d.ready.is_none() || bounds.end < d.bounds.end + 24000) {
                return preview;
            }
        } else if !paused && bounds.len() < 24000 {
            return None;
        }
        self.submit(pcm, bounds, paused);
        preview
    }
    pub fn finish(mut self, pcm: &[f32], bounds: Range<usize>, valid: impl Fn() -> bool) -> Output {
        // Audio is append-only. Identical ranges in this session identify identical samples.
        // A changed endpoint (including a final partial frame) invalidates speculative work.
        let reusable = self
            .draft
            .as_ref()
            .is_some_and(|d| d.bounds == bounds && !matches!(d.ready, Some(Err(_))));
        if !reusable {
            self.submit(pcm, bounds, true);
        }
        let mut draft = self.draft.take().unwrap();
        let result = draft.wait(&valid)?;
        if draft.edited || self.tone == "raw" {
            return Ok(result);
        }
        self.edit_draft(draft.bounds.clone(), result);
        self.draft.take().unwrap().wait(valid)
    }
}
