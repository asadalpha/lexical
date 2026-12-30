use crate::local::{self, Detector, Model};
use std::{sync::atomic::AtomicBool, time::Instant};
fn tokens(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}
fn errors(reference: &[String], actual: &[String]) -> usize {
    let mut row: Vec<_> = (0..=actual.len()).collect();
    for (i, r) in reference.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, a) in actual.iter().enumerate() {
            let cost = (diagonal + usize::from(a != r))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = cost;
        }
    }
    row[actual.len()]
}

#[test]
#[ignore = "requires local MonsoonASR fixtures and the Parakeet worker"]
fn compare_streaming_release() {
    use crate::{live, parakeet};
    use std::{fs, thread, time::Duration};
    let mut paths: Vec<_> =
        fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.tools/benchmark"))
            .unwrap()
            .flatten()
            .map(|p| p.path())
            .filter(|p| p.extension().is_some_and(|x| x == "wav"))
            .collect();
    paths.sort();
    assert!(!paths.is_empty());
    for streaming in [true, false] {
        let mut parakeet = streaming.then(|| parakeet::Worker::open().unwrap());
        let engine = (!streaming).then(live::start);
        if let Some(engine) = &engine {
            engine
                .send(live::Task::Warm(Some(Model::English), false))
                .unwrap();
        }
        let (mut total, mut wrong) = (0, 0);
        let mut times = Vec::new();
        for path in &paths {
            let mut file = hound::WavReader::open(path).unwrap();
            assert_eq!((file.spec().sample_rate, file.spec().channels), (16000, 1));
            let pcm: Vec<_> = file
                .samples::<i16>()
                .map(|x| x.unwrap() as f32 / 32768.)
                .collect();
            let mut whisper = engine
                .as_ref()
                .map(|tx| live::Live::new(tx.clone(), "raw", ""));
            let mut vad = Detector::default();
            if let Some(worker) = &mut parakeet {
                worker.begin().unwrap();
            }
            let start = Instant::now();
            for end in (800..pcm.len()).step_by(800) {
                thread::sleep(
                    (start + Duration::from_micros(end as u64 * 1_000_000 / 16000))
                        .saturating_duration_since(Instant::now()),
                );
                vad.scan(&pcm[..end], false).unwrap();
                if let Some(worker) = &mut parakeet {
                    worker.feed(&pcm[..end], false).unwrap();
                }
                if let Some(live) = &mut whisper {
                    live.tick(&pcm[..end], &vad);
                }
            }
            thread::sleep(
                (start + Duration::from_micros(pcm.len() as u64 * 1_000_000 / 16000))
                    .saturating_duration_since(Instant::now()),
            );
            let release = Instant::now();
            vad.scan(&pcm, true).unwrap();
            let bounds = vad.bounds().expect("fixture must contain speech");
            let result = match (&mut parakeet, whisper) {
                (Some(worker), _) => worker.finish(&pcm, || true).unwrap(),
                (None, Some(live)) => live.finish(&pcm, bounds, || true).unwrap().text,
                _ => unreachable!(),
            };
            let elapsed = release.elapsed().as_millis();
            times.push(elapsed);
            let reference = tokens(&fs::read_to_string(path.with_extension("txt")).unwrap());
            let count = errors(&reference, &tokens(&result));
            total += reference.len();
            wrong += count;
            println!(
                "{} {}: {elapsed} ms, {count}/{} word errors",
                if streaming { "Parakeet" } else { "Whisper" },
                path.file_stem().unwrap().to_string_lossy(),
                reference.len()
            );
        }
        times.sort_unstable();
        println!(
            "{} {wrong}/{total} errors, release-to-transcript ms: {times:?}",
            if streaming {
                "Parakeet"
            } else {
                "Whisper Base.en"
            }
        );
    }
}
#[test]
#[ignore = "requires paired local .wav and .txt fixtures in .tools/benchmark"]
fn compare() {
    let mut paths: Vec<_> =
        std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.tools/benchmark"))
            .unwrap()
            .flatten()
            .map(|p| p.path())
            .filter(|p| p.extension().is_some_and(|x| x == "wav"))
            .collect();
    paths.sort();
    assert!(!paths.is_empty());
    for model in [Model::Tiny, Model::English, Model::Multilingual] {
        local::select(model);
        local::warm(true);
        let (mut total, mut wrong) = (0, 0);
        let mut times = Vec::new();
        for path in &paths {
            let pcm: Vec<_> = hound::WavReader::open(path)
                .unwrap()
                .samples::<i16>()
                .map(|v| v.unwrap() as f32 / 32768.)
                .collect();
            let reference = tokens(&std::fs::read_to_string(path.with_extension("txt")).unwrap());
            let mut vad = Detector::default();
            vad.scan(&pcm, true).unwrap();
            let start = Instant::now();
            let result = vad
                .bounds()
                .and_then(|range| local::decode(&pcm[range], "", &AtomicBool::new(false)).ok());
            if result.is_some() {
                times.push(start.elapsed().as_millis());
            }
            let actual = result.map(|r| tokens(&r.text)).unwrap_or_default();
            total += reference.len();
            wrong += errors(&reference, &actual);
        }
        times.sort();
        println!(
            "{model:?} {wrong}/{total} errors, {} clips, ASR ms {times:?}",
            paths.len()
        );
    }
    local::warm(false);
}
