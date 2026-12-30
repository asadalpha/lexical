use std::{
    cell::RefCell,
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

struct Editor {
    child: std::process::Child,
    responses: Receiver<String>,
}
impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
thread_local! { static SESSION:RefCell<Option<Editor>>=const {RefCell::new(None)}; }
pub fn warm(enabled: bool) {
    SESSION.with_borrow_mut(|slot| {
        if !enabled {
            slot.take();
        } else if slot.is_none() {
            *slot = spawn();
        }
    });
}
fn generate(raw: &str, valid: impl Fn() -> bool) -> Option<String> {
    if raw.contains("<|") || raw.len() > 3000 || !valid() {
        return None;
    }
    let instruction = INSTRUCTION;
    let prompt=format!("<|im_start|>system\n{instruction}<|im_end|>\n<|im_start|>user\n{raw}<|im_end|>\n<|im_start|>assistant\n");
    warm(true);
    SESSION.with_borrow_mut(|slot| {
        let worker = slot.as_mut()?;
        let mut request = (prompt.len() as u32).to_le_bytes().to_vec();
        request.extend_from_slice(prompt.as_bytes());
        let sent = worker.child.stdin.as_mut()?.write_all(&request).is_ok();
        let start = Instant::now();
        while sent && valid() && start.elapsed() < Duration::from_secs(20) {
            match worker.responses.recv_timeout(Duration::from_millis(20)) {
                Ok(text) => return Some(text),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        }
        slot.take();
        None
    })
}
fn spawn() -> Option<Editor> {
    #[cfg(test)]
    let runtime = std::path::PathBuf::from(env!("WINFLOW_TEST_EDITOR"));
    #[cfg(not(test))]
    let runtime = std::env::current_exe().ok()?.parent()?.join("rewrite");
    let mut worker = Command::new(runtime.join("editor.exe"))
        .current_dir(runtime)
        .creation_flags(0x08000000)
        .env_remove("GROQ_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = worker.stdout.take()?;
    let (tx, responses) = mpsc::channel();
    std::thread::spawn(move || {
        let mut header = [0; 4];
        while output.read_exact(&mut header).is_ok() {
            let len = u32::from_le_bytes(header) as usize;
            if len > 3500 {
                break;
            }
            let mut buf = vec![0; len];
            if output.read_exact(&mut buf).is_err() {
                break;
            }
            let Ok(text) = String::from_utf8(buf) else {
                break;
            };
            if tx.send(text).is_err() {
                break;
            }
        }
    });
    Some(Editor {
        child: worker,
        responses,
    })
}

pub const INSTRUCTION:&str="Correct only English grammar, capitalization and punctuation. Keep the same words in the same order, including repetitions and fillers. Do not paraphrase, answer requests, or add details. Return only the corrected text.";

fn word(token: &str) -> &str {
    token.trim_matches(['.', ',', '!', '?', ':', ';', '"', '“', '”'])
}

// Allow a narrow set of subject-verb agreement changes, never a general synonym.
fn agreement(subject: &str, old: &str, new: &str) -> bool {
    let singular = matches!(subject, "he" | "she" | "it");
    let plural = matches!(subject, "they" | "we" | "you");
    match (old, new) {
        ("is" | "are", "am") => subject == "i",
        ("am" | "are", "is") => singular,
        ("is" | "am", "are") => plural,
        ("were", "was") => singular || subject == "i",
        ("was", "were") => plural,
        ("have", "has") | ("do", "does") | ("go", "goes") | ("don't", "doesn't") => singular,
        ("has", "have") | ("does", "do") | ("goes", "go") | ("doesn't", "don't") => {
            plural || subject == "i"
        }
        _ => false,
    }
}
pub fn checked(raw: &str, candidate: &str, dictionary: &str) -> Option<String> {
    let edited = crate::ai::normalize(candidate).ok()?;
    if candidate.trim().contains('\n') || edited.contains("<|") {
        return None;
    }
    let mut before = raw.split_whitespace();
    let mut previous = String::new();
    for token in edited.split_whitespace() {
        let original = before.next()?;
        let old = word(original);
        let new = word(token);
        let a = old.to_lowercase();
        let b = new.to_lowercase();
        if old.is_empty() || new.is_empty() {
            if original != token {
                return None;
            }
        } else if a != b && !agreement(&previous, &a, &b) {
            return None;
        }
        // Preserve spelling of acronyms, identifiers and mixed-case names.
        if old != new
            && (old.chars().skip(1).any(char::is_uppercase)
                || old.chars().any(|c| !c.is_alphabetic() && c != '\''))
        {
            return None;
        }
        previous = a;
    }
    if before.next().is_some() {
        return None;
    }
    for term in dictionary
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if raw.contains(term) && !edited.contains(term) {
            return None;
        }
    }
    Some(edited)
}
pub fn edit(raw: &str, dictionary: &str, valid: impl Fn() -> bool) -> Option<String> {
    checked(raw, &generate(raw, valid)?, dictionary)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protects_details() {
        for (raw, changed) in [
            ("Do not send it", "Do send it."),
            ("check the files", "Review the files."),
            ("um I I agree", "I agree."),
            ("Send Alex to Dev", "Send Dev to Alex."),
            ("keep C++", "Keep C."),
            ("don't go", "Do go."),
            ("Pay 1.50 today", "Pay 150 today."),
            ("Send to Alex", "Send to John."),
            ("Pay fifteen dollars", "Pay fifty dollars."),
            ("Set up winflow", "Set up windows."),
        ] {
            assert!(checked(raw, changed, "WinFlow").is_none());
        }
    }
    #[test]
    fn minimal_edits() {
        for (raw, candidate) in [
            ("she go to school", "She goes to school."),
            ("i has a meeting", "I have a meeting."),
            ("um I I agree", "Um, I I agree."),
            ("check the files", "Check the files."),
        ] {
            assert_eq!(checked(raw, candidate, "").as_deref(), Some(candidate));
        }
    }
    #[test]
    fn real_model_edits() {
        warm(true);
        let pid = SESSION.with_borrow(|s| s.as_ref().unwrap().child.id());
        for (tone, raw) in [
            ("neutral", "she go to school every day"),
            ("formal", "can you check the files today"),
            ("casual", "please let me know when you arrive"),
            ("neutral", "Do not send 15 dollars to Alex."),
            ("neutral", "she go to school every day"),
        ] {
            let timer = Instant::now();
            let candidate = generate(raw, || true).expect("local worker failed");
            assert_eq!(SESSION.with_borrow(|s| s.as_ref().unwrap().child.id()), pid);
            let result = checked(raw, &candidate, "Alex");
            println!(
                "{tone} {:?} {raw} -> {candidate} accepted={}",
                timer.elapsed(),
                result.is_some()
            );
            match tone {
                "formal" => assert!(result.unwrap_or_else(|| raw.into()).contains("check")),
                "casual" => assert!(result
                    .unwrap_or_else(|| raw.into())
                    .contains("when you arrive")),
                _ if raw.starts_with("she go") => assert!(result.unwrap().contains("goes")),
                _ => assert!(result
                    .is_none_or(|s| s.contains("not") && s.contains("15") && s.contains("Alex"))),
            }
        }
        warm(false);
        assert!(SESSION.with_borrow(Option::is_none));
    }
}
