const examples = {
  notes: ["Project notes", "I’ll send the revised notes this afternoon."],
  email: ["Email draft", "Hi Mira, can we move our call to Thursday morning?"],
  chat: ["Team chat", "I’m on my way. I’ll be there in ten minutes."],
};

const stage = document.querySelector(".demo-stage");
const examplePicker = document.querySelector(".examples");
const pickerButtons = [...examplePicker.querySelectorAll("button")];
const holdButton = document.querySelector(".hold-button");
const holdLabel = document.querySelector(".hold-label");
const documentTitle = document.querySelector("#document-title");
const transcript = document.querySelector("#transcript");
const demoStatus = document.querySelector("#demo-status");
let selection = "notes";
let input = null;

function showTranscript(animate) {
  const [title, text] = examples[selection];
  documentTitle.textContent = title;
  if (!animate) {
    transcript.textContent = text;
    return;
  }

  const words = text.split(" ");
  const nodes = words.flatMap((word, index) => {
    const span = document.createElement("span");
    span.className = "dictated-word";
    span.style.setProperty("--word", index);
    span.textContent = word;
    return index === 0 ? [span] : [" ", span];
  });
  transcript.replaceChildren(...nodes);
}

function startHold(source) {
  if (input !== null) return false;
  input = source;
  stage.dataset.state = "holding";
  holdButton.setAttribute("aria-pressed", "true");
  holdLabel.textContent = "Release to insert";
  demoStatus.textContent = "Simulating dictation";
  return true;
}

function finishHold(source, insert) {
  if (input !== source) return;
  input = null;
  stage.dataset.state = insert ? "inserted" : "ready";
  holdButton.setAttribute("aria-pressed", "false");
  holdLabel.textContent = "Hold to try";
  if (insert) showTranscript(true);
  demoStatus.textContent = insert ? "Sample inserted" : "Ready";
}

for (const button of pickerButtons) {
  button.addEventListener("click", () => {
    if (input !== null) finishHold(input, false);
    selection = button.dataset.example;
    for (const option of pickerButtons) {
      option.setAttribute("aria-pressed", String(option === button));
    }
    stage.dataset.state = "ready";
    demoStatus.textContent = "Ready";
    showTranscript(false);
  });
}

holdButton.addEventListener("pointerdown", event => {
  if (event.button !== 0 || !startHold(event.pointerId)) return;
  holdButton.setPointerCapture(event.pointerId);
});

holdButton.addEventListener("pointerup", event => finishHold(event.pointerId, true));
for (const type of ["pointercancel", "lostpointercapture"]) {
  holdButton.addEventListener(type, event => finishHold(event.pointerId, false));
}

holdButton.addEventListener("keydown", event => {
  if (event.key === "Escape" && input !== null) finishHold(input, false);
  if (event.key !== " " && event.key !== "Enter") return;
  event.preventDefault();
  if (!event.repeat) startHold(event.key);
});

holdButton.addEventListener("keyup", event => finishHold(event.key, true));
holdButton.addEventListener("click", event => {
  if (event.detail === 0 && startHold("activate")) finishHold("activate", true);
});
holdButton.addEventListener("blur", () => {
  if (input !== null) finishHold(input, false);
});
window.addEventListener("blur", () => {
  if (input !== null) finishHold(input, false);
});

examplePicker.hidden = false;
holdButton.hidden = false;
if (location.protocol === "file:") {
  const localInstaller = document.querySelector("#local-installer");
  localInstaller.href = "../src-tauri/target/release/bundle/nsis/Lexical_0.1.0_x64-setup.exe";
  localInstaller.hidden = false;
  document.querySelector("#build-link").hidden = true;
}
