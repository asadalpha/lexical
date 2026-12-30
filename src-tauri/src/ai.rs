use reqwest::blocking::{
    multipart::{Form, Part},
    Client, RequestBuilder,
};
use serde_json::{json, Value};
use std::{io::Read, time::Duration};

#[derive(Clone)]
pub struct Settings {
    pub local: bool,
    pub history: bool,
    pub microphone: Option<String>,
    pub key: String,
    pub dictionary: String,
    pub vocabulary: crate::vocabulary::Vocabulary,
    pub tone: String,
}
pub struct Groq {
    client: Client,
    base: String,
}
pub struct Transcript {
    pub text: String,
    pub raw_fallback: bool,
}
pub fn normalize(text: &str) -> Result<String, String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("No speech recognized.".into());
    }
    if text.len() > 8000 || text.chars().any(char::is_control) || text.contains("<think>") {
        return Err("Unexpected transcript format. Nothing sent.".into());
    }
    Ok(text)
}
fn request(builder: RequestBuilder, key: &str) -> Result<Value, String> {
    let response = builder.bearer_auth(key).send().map_err(|e| {
        if e.is_timeout() {
            "Groq timed out."
        } else {
            "Could not reach Groq."
        }
    })?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err("Check your Groq key and model access.".into()),
        429 => return Err("Groq rate limit reached. Try again later.".into()),
        code => return Err(format!("Groq returned HTTP {code}.")),
    }
    let mut data = Vec::new();
    response
        .take(131073)
        .read_to_end(&mut data)
        .map_err(|_| "Incomplete Groq response.")?;
    if data.len() > 131072 {
        return Err("Groq response too large.".into());
    }
    serde_json::from_slice(&data).map_err(|_| "Invalid Groq response.".into())
}
impl Groq {
    pub fn new() -> Result<Self, String> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| "Could not initialize HTTPS.")?;
        Ok(Self {
            client,
            base: "https://api.groq.com/openai/v1".into(),
        })
    }
    pub fn run(
        &self,
        wav: Vec<u8>,
        config: &Settings,
        valid: impl Fn() -> bool,
        cleaning: impl Fn(),
    ) -> Result<Transcript, String> {
        let file = Part::bytes(wav)
            .file_name("speech.wav")
            .mime_str("audio/wav")
            .map_err(|_| "Invalid audio type.")?;
        let mut form = Form::new()
            .part("file", file)
            .text("model", "whisper-large-v3-turbo")
            .text("response_format", "json")
            .text("temperature", "0");
        if !config.dictionary.is_empty() {
            form = form.text("prompt", config.dictionary.clone());
        }
        if !valid() {
            return Err("Canceled.".into());
        }
        let data = request(
            self.client
                .post(format!("{}/audio/transcriptions", self.base))
                .multipart(form),
            &config.key,
        )?;
        let raw = normalize(data["text"].as_str().ok_or("Missing transcription.")?)?;
        if !valid() {
            return Err("Canceled.".into());
        }
        if config.tone == "raw" {
            return Ok(Transcript {
                text: raw,
                raw_fallback: false,
            });
        }
        cleaning();
        let result = self.cleanup(&raw, config);
        if !valid() {
            return Err("Canceled.".into());
        }
        match result {
            Ok(text) => Ok(Transcript {
                text,
                raw_fallback: false,
            }),
            Err(_) => Ok(Transcript {
                text: raw,
                raw_fallback: true,
            }),
        }
    }
    fn cleanup(&self, raw: &str, config: &Settings) -> Result<String, String> {
        let system = crate::editor::INSTRUCTION;
        let content = json!({"transcript":raw,"vocabulary":config.dictionary});
        let body = json!({"model":"openai/gpt-oss-20b","reasoning_effort":"low","include_reasoning":false,
            "temperature":0,"max_completion_tokens":1536,"messages":[
            {"role":"system","content":system},{"role":"user","content":content.to_string()}]});
        let data = request(
            self.client
                .post(format!("{}/chat/completions", self.base))
                .json(&body),
            &config.key,
        )?;
        let choice = &data["choices"][0];
        if choice["finish_reason"] != "stop" {
            return Err("Incomplete cleanup.".into());
        }
        let text = normalize(
            choice["message"]["content"]
                .as_str()
                .ok_or("Missing cleanup.")?,
        )?;
        crate::editor::checked(raw, &text, &config.dictionary)
            .ok_or("Keep the original transcript.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    fn mock(replies: Vec<Value>) -> (Groq, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut requests = Vec::new();
            for reply in replies {
                let (mut conn, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut conn);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut headers).unwrap() > 0);
                }
                let headers = headers.to_lowercase();
                let len = headers
                    .lines()
                    .find_map(|s| s.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut bytes = vec![0; len];
                reader.read_exact(&mut bytes).unwrap();
                requests.push(headers + &String::from_utf8_lossy(&bytes));
                let body = reply.to_string();
                write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
            requests
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        (Groq { client, base }, handle)
    }
    fn config() -> Settings {
        Settings {
            local: false,
            history: false,
            microphone: None,
            key: "fake".into(),
            tone: "formal".into(),
            dictionary: "WinFlow".into(),
            vocabulary: Default::default(),
        }
    }
    #[test]
    fn sends_wav_and_edits_transcript() {
        let (api, server) = mock(vec![
            json!({"text":"um test WinFlow"}),
            json!({"choices":[{"finish_reason":"stop","message":{"content":"Um, test WinFlow."}}]}),
        ]);
        let output = api
            .run(b"RIFF".to_vec(), &config(), || true, || {})
            .unwrap();
        assert_eq!(output.text, "Um, test WinFlow.");
        assert!(!output.raw_fallback);
        let requests = server.join().unwrap();
        for expected in [
            "post /audio/transcriptions",
            "authorization: bearer fake",
            "audio/wav",
            "RIFF",
            "whisper-large-v3-turbo",
            "WinFlow",
        ] {
            assert!(requests[0].contains(expected));
        }
        for expected in [
            "post /chat/completions",
            "um test WinFlow",
            "openai/gpt-oss-20b",
        ] {
            assert!(requests[1].contains(expected));
        }
    }
    #[test]
    fn recovers_original_if_number_changes() {
        let (api, server) = mock(vec![
            json!({"text":"pay 50"}),
            json!({"choices":[{"finish_reason":"stop","message":{"content":"Pay 500."}}]}),
        ]);
        let out = api.run(vec![1], &config(), || true, || {}).unwrap();
        assert!(out.raw_fallback);
        assert_eq!(out.text, "pay 50");
        server.join().unwrap();
    }
    #[test]
    fn canceled_after_asr_skips_cleanup() {
        let (api, server) = mock(vec![json!({"text":"hello"})]);
        let first = std::cell::Cell::new(true);
        assert!(api
            .run(vec![1], &config(), || first.replace(false), || panic!())
            .is_err());
        server.join().unwrap();
    }
}
