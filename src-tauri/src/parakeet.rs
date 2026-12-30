use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

pub struct Worker {
    child: Child,
    input: SyncSender<Vec<u8>>,
    results: Receiver<String>,
    fed: usize,
}

fn directory() -> Option<PathBuf> {
    #[cfg(test)]
    let dir = PathBuf::from(env!("WINFLOW_TEST_EDITOR"));
    #[cfg(not(test))]
    let dir = std::env::current_exe().ok()?.parent()?.join("rewrite");
    Some(dir.parent()?.join("parakeet"))
}

pub fn installed() -> bool {
    directory().is_some_and(|dir| {
        dir.join("parakeet.gguf").is_file() && dir.join("parakeet.exe").is_file()
    })
}

impl Worker {
    pub fn open() -> Result<Self, String> {
        let dir = directory().ok_or("Cannot locate the Parakeet directory.")?;
        if !dir.join("parakeet.gguf").is_file() {
            return Err("Parakeet is missing. Run prepare-parakeet.ps1 first.".into());
        }
        let mut command = Command::new(dir.join("parakeet.exe"));
        if std::env::var_os("WINFLOW_PARAKEET_VULKAN").as_deref() == Some(std::ffi::OsStr::new("1"))
        {
            command.arg("--vulkan");
        }
        let mut child = command
            .current_dir(dir)
            .creation_flags(0x08000000)
            .env_remove("GROQ_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot start Parakeet: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (input, packets) = mpsc::sync_channel::<Vec<u8>>(160);
        let (responses, results) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            while let Ok(packet) = packets.recv() {
                if stdin.write_all(&packet).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut header = [0; 4];
            while stdout.read_exact(&mut header).is_ok() {
                let size = u32::from_le_bytes(header) as usize;
                if size > 8000 {
                    break;
                }
                let mut bytes = vec![0; size];
                if stdout.read_exact(&mut bytes).is_err() {
                    break;
                }
                let Ok(text) = String::from_utf8(bytes) else {
                    break;
                };
                if responses.send(text).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            results,
            fed: 0,
        })
    }

    fn packet(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.input
            .try_send(bytes)
            .map_err(|_| "Parakeet stopped or fell behind.".into())
    }

    pub fn begin(&mut self) -> Result<(), String> {
        self.fed = 0;
        self.packet(u32::MAX.to_le_bytes().to_vec())
    }

    pub fn feed(&mut self, pcm: &[f32], final_chunk: bool) -> Result<(), String> {
        let rest = pcm.get(self.fed..).ok_or("Invalid capture length.")?;
        if rest.is_empty() || (!final_chunk && rest.len() < 3200) {
            return Ok(());
        }
        let mut packet = (rest.len() as u32).to_le_bytes().to_vec();
        for sample in rest {
            packet.extend_from_slice(&sample.to_le_bytes());
        }
        self.packet(packet)?;
        self.fed = pcm.len();
        Ok(())
    }

    pub fn finish(&mut self, pcm: &[f32], valid: impl Fn() -> bool) -> Result<String, String> {
        self.feed(pcm, true)?;
        self.packet(0u32.to_le_bytes().to_vec())?;
        let deadline = Instant::now() + Duration::from_secs(12);
        while valid() && Instant::now() < deadline {
            match self.results.recv_timeout(Duration::from_millis(20)) {
                Ok(text) => return Ok(text),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Parakeet stopped during transcription.".into())
                }
            }
        }
        Err(if valid() {
            "Parakeet timed out."
        } else {
            "Canceled."
        }
        .into())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
