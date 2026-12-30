#![cfg_attr(not(test), windows_subsystem = "windows")]
mod ai;
mod audio;
#[cfg(test)]
mod benchmark;
mod editor;
mod history;
mod input;
mod live;
mod local;
mod overlay;
mod parakeet;
mod vocabulary;
use input::Edge;
use std::{
    sync::{
        atomic::Ordering::SeqCst,
        mpsc::{self, RecvTimeoutError},
        Mutex,
    },
    time::{Duration, Instant},
};
use tauri::Manager;

#[derive(Clone, serde::Serialize)]
struct Status {
    mic_test: bool,
    mic_level: u32,
    mic_message: String,
    model: local::Model,
    shortcut: String,
    ready: bool,
    preview: String,
    local: bool,
    history: bool,
    configured: bool,
    result: String,
    delivery_failed: bool,
    result_revision: u32,
    busy: bool,
    available: bool,
    armed: bool,
    recording: bool,
    message: String,
    duration: u32,
}
static STATUS: Mutex<Status> = Mutex::new(Status {
    mic_test: false,
    mic_level: 0,
    mic_message: String::new(),
    model: local::Model::English,
    shortcut: String::new(),
    ready: false,
    preview: String::new(),
    local: true,
    history: false,
    configured: false,
    result: String::new(),
    delivery_failed: false,
    result_revision: 0,
    busy: false,
    available: true,
    armed: false,
    recording: false,
    message: String::new(),
    duration: 0,
});
#[tauri::command]
fn status() -> Status {
    STATUS.lock().unwrap().clone()
}
#[tauri::command]
fn microphones() -> Result<audio::Inputs, String> {
    audio::inputs()
}
#[tauri::command]
fn test_microphone(
    queue: tauri::State<'_, mpsc::SyncSender<Edge>>,
    selected: Option<String>,
    enabled: bool,
) -> Result<(), String> {
    let event = if enabled {
        Edge::TestMic(selected)
    } else {
        Edge::StopMicTest
    };
    queue
        .try_send(event)
        .map_err(|_| "Microphone controls are busy. Try again.".into())
}
fn microphone_test_status(active: bool, level: u32, message: &str) {
    let mut state = STATUS.lock().unwrap();
    state.mic_test = active;
    state.mic_level = level;
    state.mic_message = message.into();
}
#[tauri::command]
fn toggle(
    queue: tauri::State<'_, mpsc::SyncSender<Edge>>,
    model: local::Model,
    shortcut: String,
    key: String,
    tone: String,
    dictionary: String,
    vocabulary: Option<Vec<vocabulary::Term>>,
    local: bool,
    history: bool,
    microphone: Option<String>,
) -> Result<Status, String> {
    let mut state = STATUS.lock().unwrap();
    if !state.available || state.busy {
        return Err("Wait for processing to finish.".into());
    }
    let mut settings = SETTINGS.lock().unwrap();
    if !state.armed {
        if local && model == local::Model::Parakeet && !parakeet::installed() {
            return Err("Parakeet is missing. Run prepare-parakeet.ps1 first.".into());
        }
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_F13, VK_RCONTROL};
        let vk = match shortcut.as_str() {
            "fn" => VK_F13,
            "ctrl" => VK_RCONTROL,
            _ => return Err("Choose a recording key.".into()),
        };
        let secret = if key.trim().is_empty() {
            settings.as_ref().map(|s| s.key.clone()).unwrap_or_default()
        } else {
            key.trim().to_owned()
        };
        if !local && (secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_graphic())) {
            return Err("Enter a valid Groq key.".into());
        }
        if dictionary.chars().count() > 200 || !matches!(tone.as_str(), "neutral" | "raw") {
            return Err("Check cleanup and vocabulary.".into());
        }
        let (vocabulary, hints) = vocabulary::Vocabulary::compile(vocabulary.unwrap_or_default())?;
        let dictionary = if hints.is_empty() { dictionary } else { hints };
        state.configured = !secret.is_empty();
        state.model = model;
        state.shortcut = shortcut;
        input::TRIGGER.store(vk as usize, SeqCst);
        state.local = local;
        state.history = history;
        *settings = Some(ai::Settings {
            local,
            history,
            microphone,
            key: secret,
            tone,
            dictionary: dictionary.trim().into(),
            vocabulary,
        });
    }
    let preload = !state.armed && local;
    let rewrite = preload && settings.as_ref().is_some_and(|s| s.tone != "raw");
    queue
        .try_send(Edge::Warm(preload.then_some(model), rewrite))
        .map_err(|_| "Shortcut unavailable. Try again.")?;
    state.armed = !state.armed;
    input::ARMED.store(state.armed, SeqCst);
    if !state.armed {
        input::cancel();
    }
    state.recording = false;
    state.preview.clear();
    state.ready = false;
    state.message = if state.armed {
        "Ready in external editors."
    } else {
        "Shortcut off."
    }
    .into();
    state.duration = 0;
    Ok(state.clone())
}
static SETTINGS: Mutex<Option<ai::Settings>> = Mutex::new(None);
#[tauri::command]
fn clear() -> Status {
    let mut s = STATUS.lock().unwrap();
    s.result.clear();
    s.delivery_failed = false;
    if !s.armed && !s.busy {
        SETTINGS.lock().unwrap().take();
        s.configured = false;
    }
    s.clone()
}
fn update(message: impl Into<String>, recording: bool, duration: u32) {
    let mut s = STATUS.lock().unwrap();
    if s.armed {
        s.message = message.into();
        s.recording = recording;
        s.preview.clear();
        s.ready = false;
        s.duration = duration;
    }
}
struct Session {
    parakeet: Option<parakeet::Worker>,
    detector: local::Detector,
    live: Option<live::Live>,
    id: usize,
    target: input::Target,
    audio: audio::Recording,
    start: Instant,
}
impl Session {
    fn tick(&mut self) -> Result<(), String> {
        let pcm = self.audio.drain()?;
        self.detector.scan(pcm, false)?;
        if let Some(worker) = &mut self.parakeet {
            return worker.feed(pcm, false);
        }
        if let Some(live) = self.live.as_mut() {
            let preview = live.tick(pcm, &self.detector);
            let mut state = STATUS.lock().unwrap();
            if state.recording && input::valid(self.id) {
                if let Some(text) = preview {
                    state.preview = text;
                }
                state.ready = live.ready(&self.detector);
            }
        }
        Ok(())
    }
}
fn process(
    mut s: Session,
    client: &mut Option<Result<ai::Groq, String>>,
    warm_parakeet: &mut Option<parakeet::Worker>,
    released_at: Instant,
) -> Result<(String, String, u32, bool), String> {
    let pcm = s.audio.finish()?;
    s.detector.scan(&pcm, true)?;
    let bounds = s.detector.bounds().ok_or("No sustained speech detected.")?;
    let ms = bounds.len() as u32 / 16;
    if !input::valid(s.id) {
        return Err("Canceled.".into());
    }
    let config = SETTINGS
        .lock()
        .unwrap()
        .clone()
        .ok_or("Missing Groq settings.")?;
    update("Transcribing…", false, ms);
    let mut result = if let Some(mut parakeet) = s.parakeet.take() {
        let text = parakeet.finish(&pcm, || input::valid(s.id))?;
        *warm_parakeet = Some(parakeet);
        s.live
            .ok_or("Missing local editor.")?
            .edit_final(text, || input::valid(s.id))?
    } else if config.local {
        s.live
            .ok_or("Recording mode changed.")?
            .finish(&pcm, bounds, || input::valid(s.id))?
    } else {
        client
            .get_or_insert_with(ai::Groq::new)
            .as_ref()
            .map_err(Clone::clone)?
            .run(
                audio::encode(&pcm[bounds], 16000).map_err(|e| e.to_string())?,
                &config,
                || input::valid(s.id),
                || update("Cleaning up…", false, ms),
            )?
    };
    if !input::valid(s.id) {
        return Err("Canceled.".into());
    }
    result.text = config.vocabulary.apply(&result.text);
    let application = if config.history {
        s.target.app_name()
    } else {
        None
    };
    let speech_model = if config.local {
        match STATUS.lock().unwrap().model {
            local::Model::Tiny => "Whisper Tiny English",
            local::Model::English => "Whisper Base English",
            local::Model::Multilingual => "Whisper Base Multilingual",
            local::Model::Parakeet => "Parakeet Unified English",
        }
    } else {
        "Whisper Large V3 Turbo"
    };
    let delivery = input::deliver(s.id, s.target, &result.text);
    let delivery_failed = delivery.is_err();
    let mut message = match delivery {
        Err(e) => e,
        Ok(()) if result.raw_fallback => "Kept the original wording.".into(),
        Ok(()) => "Text sent to editor.".into(),
    };
    if config.history
        && history::save(
            if config.local { "Offline" } else { "Groq" },
            &result.text,
            ms,
            history::Details {
                application,
                model: speech_model,
                processing: if config.tone == "raw" {
                    "Transcription only"
                } else if result.raw_fallback {
                    "Grammar cleanup skipped"
                } else {
                    "Grammar and punctuation"
                },
                latency: released_at.elapsed().as_millis() as u32,
            },
        )
        .is_err()
    {
        message.push_str(" History could not be saved.");
    }
    Ok((message, result.text, ms, delivery_failed))
}
fn worker(rx: mpsc::Receiver<Edge>) {
    let mut client = None;
    let engine = live::start();
    let mut warm_parakeet = None;
    let mut use_parakeet = false;
    let mut active: Option<Session> = None;
    let mut meter: Option<(audio::Meter, Instant)> = None;
    loop {
        let event = if active.is_some() || meter.is_some() {
            rx.recv_timeout(Duration::from_millis(50))
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        if let Some((stream, deadline)) = &meter {
            let failed = stream.failed.load(SeqCst);
            if failed || Instant::now() >= *deadline {
                meter = None;
                microphone_test_status(
                    false,
                    0,
                    if failed {
                        "Microphone disconnected."
                    } else {
                        "Microphone test ended."
                    },
                );
            } else {
                microphone_test_status(true, stream.level.load(SeqCst), "");
            }
        }
        if let Some(s) = active.as_ref() {
            if !input::valid(s.id)
                || s.start.elapsed() >= Duration::from_secs(30)
                || s.audio.failed.load(SeqCst)
            {
                active.take();
                update("Canceled, timed out or microphone lost.", false, 0);
            }
        }
        match event {
            Ok(Edge::TestMic(selected)) => {
                if active.is_some() {
                    microphone_test_status(
                        false,
                        0,
                        "Finish dictating before testing the microphone.",
                    );
                    continue;
                }
                meter = None;
                match audio::test(selected.as_deref()) {
                    Ok(stream) => {
                        meter = Some((stream, Instant::now() + Duration::from_secs(15)));
                        microphone_test_status(true, 0, "");
                    }
                    Err(error) => microphone_test_status(false, 0, &error),
                }
            }
            Ok(Edge::StopMicTest) => {
                meter = None;
                microphone_test_status(false, 0, "");
            }
            Ok(Edge::Warm(speech, editing)) => {
                use_parakeet = speech == Some(local::Model::Parakeet);
                warm_parakeet = if use_parakeet {
                    parakeet::Worker::open().ok()
                } else {
                    None
                };
                let _ = engine.send(live::Task::Warm(
                    speech.filter(|m| *m != local::Model::Parakeet),
                    editing,
                ));
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(s) = active.as_mut() {
                    if let Err(e) = s.tick() {
                        active.take();
                        update(e, false, 0);
                    }
                }
            }
            Ok(Edge::Cancel) => {
                active.take();
                update("Canceled.", false, 0);
            }
            Ok(Edge::Start(id, window)) if input::valid(id) => {
                if meter.take().is_some() {
                    microphone_test_status(false, 0, "Microphone test stopped for dictation.");
                }
                match input::capture_target(window).and_then(|target| {
                    let selected = SETTINGS
                        .lock()
                        .unwrap()
                        .as_ref()
                        .and_then(|c| c.microphone.clone());
                    let audio = audio::start(selected.as_deref())?;
                    let live = SETTINGS
                        .lock()
                        .unwrap()
                        .as_ref()
                        .filter(|c| c.local)
                        .map(|c| live::Live::new(engine.clone(), &c.tone, &c.dictionary));
                    Ok(Session {
                        parakeet: if use_parakeet {
                            let mut worker = match warm_parakeet.take() {
                                Some(worker) => worker,
                                None => parakeet::Worker::open()?,
                            };
                            worker.begin()?;
                            Some(worker)
                        } else {
                            None
                        },
                        live,
                        detector: local::Detector::default(),
                        id,
                        target,
                        audio,
                        start: Instant::now(),
                    })
                }) {
                    Ok(session) => {
                        active = Some(session);
                        update("Listening…", true, 0);
                    }
                    Err(e) => update(e, false, 0),
                }
            }
            Ok(Edge::Stop(released_at)) => {
                if let Some(s) = active.take() {
                    input::BUSY.store(true, SeqCst);
                    {
                        let mut state = STATUS.lock().unwrap();
                        state.busy = true;
                    }
                    update("Checking audio…", false, 0);
                    let outcome = process(s, &mut client, &mut warm_parakeet, released_at);
                    let mut state = STATUS.lock().unwrap();
                    match outcome {
                        Ok(result) => {
                            (
                                state.message,
                                state.result,
                                state.duration,
                                state.delivery_failed,
                            ) = result;
                            state.result_revision = state.result_revision.wrapping_add(1);
                        }
                        Err(error) => state.message = error,
                    }
                    state.busy = false;
                    input::BUSY.store(false, SeqCst);
                }
            }
            _ => {}
        }
    }
}
fn apply_window_icons(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    use windows_sys::Win32::{System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};
    let hwnd = window.hwnd()?.0;
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        // Tauri embeds the bundle icon as resource 32512.
        let resource = 32512usize as *const u16;
        for (kind, width, height) in [
            (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
            (ICON_BIG, SM_CXICON, SM_CYICON),
        ] {
            let icon = LoadImageW(
                module,
                resource,
                IMAGE_ICON,
                GetSystemMetrics(width),
                GetSystemMetrics(height),
                LR_SHARED,
            );
            if !icon.is_null() {
                SendMessageW(hwnd, WM_SETICON, kind as usize, icon as isize);
            }
        }
    }
    Ok(())
}

fn main() {
    if let Ok(key) = std::env::var("GROQ_API_KEY") {
        if !key.trim().is_empty() {
            *SETTINGS.lock().unwrap() = Some(ai::Settings {
                local: false,
                history: false,
                microphone: None,
                key: key.trim().into(),
                tone: "neutral".into(),
                dictionary: String::new(),
                vocabulary: Default::default(),
            });
            STATUS.lock().unwrap().configured = true;
        }
    }
    STATUS.lock().unwrap().message = "Shortcut off.".into();
    let (tx, rx) = mpsc::sync_channel(16);
    let control = tx.clone();
    std::thread::spawn(overlay::run);
    std::thread::spawn(move || worker(rx));
    std::thread::spawn(move || {
        if let Err(e) = input::listen(tx) {
            input::ARMED.store(false, SeqCst);
            let mut state = STATUS.lock().unwrap();
            state.available = false;
            state.armed = false;
            state.message = e;
        }
    });
    tauri::Builder::default()
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                apply_window_icons(&window)?;
            }
            Ok(())
        })
        .manage(control)
        .invoke_handler(tauri::generate_handler![
            status,
            microphones,
            test_microphone,
            toggle,
            clear,
            history::history,
            history::delete_history,
            history::history_retention,
            history::set_history_retention
        ])
        .run(tauri::generate_context!())
        .expect("Lexical startup failed");
}
