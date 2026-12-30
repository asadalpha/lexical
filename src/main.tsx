import { useEffect, useRef, useState, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { invoke, isTauri } from "@tauri-apps/api/core";
import "./style.css";

const lexicalIcon = new URL("../docs/lexical-icon.png", import.meta.url).href;

type Status = { mic_test?:boolean; mic_level?:number; mic_message?:string; ready?:boolean; preview?:string; delivery_failed?:boolean; result_revision?:number; configured:boolean; result:string; busy:boolean; available:boolean; armed: boolean; recording: boolean; message: string; duration: number };
type Microphones = { default: string|null; devices: string[] };

type Entry = {
  id:number; created:number; mode:string; text:string; duration:number;
  application?:string|null; model?:string|null; processing?:string|null; latency?:number|null;
};
type Term = {spelling:string; aliases:string};
const modelNames: Record<string,string> = {
  english:"Whisper Base English", parakeet:"Parakeet Unified English",
  tiny:"Whisper Tiny English", multilingual:"Whisper Base Multilingual",
};
const preferencesKey = "winflow.preferences.v1";
function readPreferences() {
  const defaults = {local:true,history:false,tone:"neutral",model:"english",shortcut:"ctrl",microphone:""};
  try {
    const saved = JSON.parse(localStorage.getItem(preferencesKey) ?? "null");
    if (!saved) return defaults;
    return {
      local: saved.local !== false,
      history: saved.history === true,
      tone: saved.tone === "raw" ? "raw" : "neutral",
      model: typeof saved.model === "string" && Object.prototype.hasOwnProperty.call(modelNames,saved.model) ? saved.model : "english",
      shortcut: saved.shortcut === "fn" ? "fn" : "ctrl",
      microphone: typeof saved.microphone === "string" ? saved.microphone : "",
    };
  } catch {
    return defaults;
  }
}

function Modal({title,onClose,children}:{title:string;onClose:()=>void;children:ReactNode}) {
  const dialog=useRef<HTMLDialogElement>(null);
  useEffect(()=>{dialog.current?.showModal()},[]);
  return <dialog ref={dialog} className="dialog-card" aria-label={title} onCancel={e=>{e.preventDefault();onClose()}}>
    <h2>{title}</h2>{children}
  </dialog>;
}
function MicTest({device,name,status,onClose}:{device:string;name:string;status:Status;onClose:()=>void}) {
  const [heard,setHeard]=useState(false);
  const [error,setError]=useState("");
  useEffect(()=>{
    let active=true;
    invoke("test_microphone",{selected:device||null,enabled:true}).catch(e=>{if(active)setError(String(e));});
    return ()=>{
      active=false;
      void invoke("test_microphone",{enabled:false}).catch(()=>{});
    };
  },[device]);
  useEffect(()=>{if(status.mic_test&&(status.mic_level??0)>4)setHeard(true)},[status.mic_test,status.mic_level]);
  return <Modal title="Test microphone" onClose={onClose}>
    <p>{name}</p>
    <label className="meter-label">Input level <meter min={0} max={100} value={status.mic_test?status.mic_level??0:0}/></label>
    <p role="status">{error||status.mic_message||(heard?"Signal detected.":status.mic_test?"Speak a few words to check the level.":"Opening microphone…")}</p>
    <div className="dialog-footer"><span className="muted">Stops automatically after 15 seconds.</span><button className="control" onClick={onClose}>Close test</button></div>
  </Modal>;
}
function Vocabulary({terms,onSave,onClose}:{terms:Term[];onSave:(next:Term[])=>void;onClose:()=>void}) {
  const [draft,setDraft]=useState<Term[]>(()=>terms.length?terms.map(term=>({...term})):[{spelling:"",aliases:""}]);
  const [error,setError]=useState("");
  const change=(index:number, field:keyof Term, value:string)=>setDraft(previous=>previous.map((term,i)=>i===index?{...term,[field]:value}:term));
  return <Modal title="Vocabulary" onClose={onClose}>
    <p>Names and words Lexical should spell right. Phrases match only when said in full.</p>
    <form onSubmit={event=>{
      event.preventDefault();
      const next=draft.map(t=>({spelling:t.spelling.trim(),aliases:t.aliases.trim()})).filter(t=>t.spelling||t.aliases);
      if(next.some(t=>!t.spelling)){setError("Enter a spelling for each set of aliases.");return;}
      onSave(next);
    }}>
      <div className="vocabulary-list">{draft.map((term,index)=><div className="vocabulary-row" key={index}>
        <label>Spell as<input autoFocus={index===0} maxLength={100} value={term.spelling} onChange={e=>change(index,"spelling",e.target.value)} placeholder="e.g. cappuccino"/></label>
        <label>Misheard as <span className="muted">optional</span><input maxLength={300} value={term.aliases} onChange={e=>change(index,"aliases",e.target.value)} placeholder="e.g. capuchin, cap a chino"/></label>
        <button className="icon-button" type="button" aria-label={`Remove term ${index+1}`} onClick={()=>setDraft(draft.filter((_,i)=>i!==index))}>×</button>
      </div>)}</div>
      {error&&<p className="notice" role="alert">{error}</p>}
      <div className="dialog-footer">
        <button type="button" className="control" disabled={draft.length>=50} onClick={()=>setDraft([...draft,{spelling:"",aliases:""}])}>Add term</button>
        <button type="submit" className="control">Done</button>
      </div>
    </form>
  </Modal>;
}
function age(timestamp:number) {
  const minutes=Math.max(0,Math.floor((Date.now()/1000-timestamp)/60));
  if(minutes<1)return "Just now";
  if(minutes<60)return `${minutes}m ago`;
  const hours=Math.floor(minutes/60);
  return hours<24?`${hours}h ago`:`${Math.floor(hours/24)}d ago`;
}
function History({revision,onOutput}:{revision:number;onOutput:()=>void}) {
  const [rows,setRows]=useState<Entry[]>([]);
  const [error,setError]=useState("");
  const [query,setQuery]=useState("");
  const [selected,setSelected]=useState<number>();
  const [confirm,setConfirm]=useState<number>();
  const [retention,setRetention]=useState<number>();
  const [saving,setSaving]=useState(false);
  const [feedback,setFeedback]=useState("");
  const [generation,refresh]=useState(0);
  useEffect(()=>{
    let active=true;
    invoke<Entry[]>("history").then(data=>{if(active)setRows(data)}).catch(e=>{if(active)setError(String(e))});
    return ()=>{active=false};
  },[revision,generation]);
  const matches=query.trim().toLowerCase();
  const filtered=rows.filter(row=>!matches||[row.text,row.application,row.model].some(value=>value?.toLowerCase().includes(matches)));
  const current=filtered.find(row=>row.id===selected)??filtered[0];
  async function remove(id:number){
    try {await invoke("delete_history",{id});setConfirm(undefined);refresh(n=>n+1)}
    catch(e){setError(String(e))}
  }
  const openRetention=()=>invoke<number>("history_retention").then(setRetention).catch(e=>setError(String(e)));
  async function saveRetention(){
    setSaving(true);
    try {
      await invoke("set_history_retention",{days:retention});
      setRetention(undefined);
      refresh(n=>n+1);
    } catch(e){setError(String(e))} finally{setSaving(false)}
  }
  return <>
    <header className="history-header"><h1>History</h1><button className="control" onClick={openRetention}>Retention</button></header>
    {error&&<p className="notice" role="alert">{error}</p>}
    <div className="history-panes">
      <aside className="history-list">
        <div className="search"><Icon name="Search"/><input aria-label="Search history" placeholder="Search history" value={query} onChange={e=>{setQuery(e.target.value);setFeedback("")}}/></div>
        <div className="history-results">
          {!filtered.length&&<p className="history-empty">{rows.length?"No matching dictations.":"No saved dictations."}</p>}
          {filtered.map(row=><button className="history-item" key={row.id} aria-pressed={row.id===current?.id} onClick={()=>{setSelected(row.id);setFeedback("")}}>
            <strong>{row.text}</strong><time dateTime={new Date(row.created*1000).toISOString()}>{age(row.created)}</time>
            <small>Dictation · {row.application||row.mode}</small>
          </button>)}
        </div>
      </aside>
      <article className="history-detail">
        {current?<>
          <div className="history-detail-head">
            <div><h2>Dictation</h2><time dateTime={new Date(current.created*1000).toISOString()} title={new Date(current.created*1000).toLocaleString()}>{age(current.created)}</time></div>
            <div className="icon-actions">
              <button className="icon-button" aria-label="Copy transcript" title="Copy transcript" onClick={()=>navigator.clipboard.writeText(current.text).then(()=>setFeedback("Copied.")).catch(e=>setError(String(e)))}><Icon name="Copy"/></button>
              <button className="icon-button" aria-label="Delete transcript" title="Delete transcript" onClick={()=>setConfirm(current.id)}><Icon name="Delete"/></button>
            </div>
          </div>
          <p className="history-text">{current.text}</p>
          <p role="status">{feedback}</p>
          <dl className="history-meta">
            <dt>Application</dt><dd>{current.application??"—"}</dd>
            <dt>Processing</dt><dd>{current.processing??current.mode}</dd>
            <dt>Speech model</dt><dd>{current.model??"—"}</dd>
            <dt>Latency</dt><dd>{current.latency==null?"—":`${current.latency} ms`}</dd>
            <dt>Audio duration</dt><dd>{(current.duration/1000).toFixed(1)} s</dd>
          </dl>
        </>:rows.length ? <p>No dictations match this search.</p> : <div className="history-empty-state">
          <h2>No transcripts yet</h2><p>Save future dictations on this PC to see them here.</p>
          <button className="control" onClick={onOutput}>Open Output settings</button>
        </div>}
      </article>
    </div>
    {confirm!==undefined&&<Modal title={confirm===0?"Delete all history?":"Delete this transcript?"} onClose={()=>setConfirm(undefined)}>
      <p>This removes the saved text from this PC.</p>
      {error&&<p className="notice" role="alert">{error}</p>}
      <div className="dialog-footer"><button className="control" onClick={()=>setConfirm(undefined)}>Cancel</button><button className="control danger" onClick={()=>remove(confirm)}>Delete</button></div>
    </Modal>}
    {retention!==undefined&&confirm===undefined&&<Modal title="History retention" onClose={()=>{if(!saving)setRetention(undefined)}}>
      <label>Keep transcripts <select value={retention} onChange={e=>setRetention(Number(e.target.value))}>
        <option value={0}>Until I delete them</option><option value={7}>7 days</option><option value={30}>30 days</option><option value={90}>90 days</option>
      </select></label>
      {retention>0&&<p>Saving removes transcripts older than {retention} days.</p>}
      {error&&<p className="notice" role="alert">{error}</p>}
      <div className="dialog-footer"><button className="clear danger" disabled={!rows.length||saving} onClick={()=>{setRetention(undefined);setConfirm(0)}}>Delete all history</button><span><button className="clear" disabled={saving} onClick={()=>setRetention(undefined)}>Cancel</button> <button className="control" disabled={saving} onClick={saveRetention}>Save</button></span></div>
    </Modal>}
  </>;
}
type Page = "General" | "Output" | "History";
const paths = {
  General:"M4 7h16M4 17h16M9 4v6m6 4v6",
  Output:"M4 6h16m-8 0v13m-3 0h6",
  History:"M3 5v5h5M3 10a9 9 0 1 1 1 7m8-10v5l3 2",
  Search:"M16 16l4 4M18 11a7 7 0 1 1-14 0 7 7 0 0 1 14 0Z",
  Key:"M3 6h18v12H3zm4 4h.01m4 0h.01m4 0h.01m-7 4h8",
  Voice:"M4 10v4m4-7v10m4-13v16m4-13v10m4-7v4",
  Device:"M9 5a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0zm-3 6a6 6 0 0 0 12 0m-6 6v4",
  Privacy:"M12 3l7 3v6c0 4-7 8-7 8s-7-4-7-8V6z",
  Language:"M3 5h12M9 3v2M5 9c2 4 5 6 8 7M13 6c-1 5-4 8-8 10m10 4 3-8 3 8m-5-3h4",
  Guide:"M12 3l2.7 6.3L21 12l-6.3 2.7L12 21l-2.7-6.3L3 12l6.3-2.7z",
  Hold:"M7 13V7a1.5 1.5 0 0 1 3 0v4-7a1.5 1.5 0 0 1 3 0v7-5a1.5 1.5 0 0 1 3 0v6-3a1.5 1.5 0 0 1 3 0v6a6 6 0 0 1-6 6h-1c-2 0-3.5-1-4.7-2.6L4 14a1.5 1.5 0 0 1 2.3-1.9L8 14",
  Side:"M4 8h16m-4-4 4 4-4 4M20 16H4m4-4-4 4 4 4",
  Chevron:"m8 10 4 4 4-4",
  Copy:"M8 8h12v12H8zM16 4H4v12",
  Delete:"M4 6h16M9 6V3h6v3m3 0-1 15H7L6 6m4 4v7m4-7v7",
};
function Icon({name}:{name:keyof typeof paths}) {
  return <svg viewBox="0 0 24 24" aria-hidden="true"><path d={paths[name]}/></svg>;
}
function Row({name,icon,children,keycap=false}:{name:string; icon:keyof typeof paths; children:ReactNode; keycap?:boolean}) {
  return <label className="row"><span className="row-label"><Icon name={icon}/>{name}</span><span className={"row-value"+(keycap?" keycap":"")}>{children}<span className="select-chevron"><Icon name="Chevron"/></span></span></label>;
}
function App() {
  const [initial]=useState(readPreferences);
  const [page,setPage]=useState<Page>("General");
  const [query,setQuery]=useState("");
  const search=useRef<HTMLInputElement>(null);
  const [local,setLocal]=useState(initial.local);
  const [history,setHistory]=useState(initial.history);
  const [state,setState]=useState<Status>({configured:false,result:"",busy:false,available:false,armed:false,recording:false,message:"Checking desktop connection…",duration:0});
  const [key,setKey]=useState("");
  const [tone,setTone]=useState(initial.tone);
  const [model,setModel]=useState(initial.model);
  const [shortcut,setShortcut]=useState(initial.shortcut);
  const [microphone,setMicrophone]=useState(initial.microphone);
  const [inputs,setInputs]=useState<Microphones>();
  const [micOpen,setMicOpen]=useState(false);
  const [terms,setTerms]=useState<Term[]>(()=>{
    try {
      const saved: unknown=JSON.parse(localStorage.getItem("winflow.vocabulary.v1")??"[]");
      return Array.isArray(saved)?saved.filter((term):term is Term=>term && typeof term.spelling==="string" && typeof term.aliases==="string"):[];
    } catch {return [];}
  });
  const [vocabularyOpen,setVocabularyOpen]=useState(false);
  const [error,setError]=useState("");
  const [copyStatus,setCopyStatus]=useState("");
  const [guide,setGuide]=useState(()=>localStorage.getItem("winflow.setup.complete")!=="yes");
  const [tested,setTested]=useState(false);
  const keyLabel=shortcut==="fn"?"F13":"Right Ctrl";
  const term=query.trim().toLocaleLowerCase();
  const matches=(words:string)=>!term||words.toLocaleLowerCase().includes(term);
  const show=(parent:Page,words:string)=>term?matches(words):page===parent;
  const go=(next:Page)=>{setQuery("");setPage(next)};
  const finishGuide=()=>{localStorage.setItem("winflow.setup.complete","yes");setGuide(false)};
  useEffect(()=>{
    try {localStorage.setItem(preferencesKey,JSON.stringify({local,history,tone,model,shortcut,microphone}));}
    catch {setError("Lexical could not save settings on this PC.");}
  },[local,history,tone,model,shortcut,microphone]);
  useEffect(()=>{
    if(!isTauri())return;
    let active=true;
    const refresh=()=>invoke<Microphones>("microphones").then(value=>{if(active)setInputs(value);}).catch(e=>{if(active)setError(String(e));});
    void refresh();
    window.addEventListener("focus",refresh);
    return ()=>{active=false;window.removeEventListener("focus",refresh);};
  },[]);
  useEffect(()=>setCopyStatus(""),[state.result,state.result_revision]);
  useEffect(()=>{
    if(state.result && /^(Text sent|Kept the original wording)/.test(state.message)) setTested(true);
  },[state.result,state.message]);
  useEffect(()=>{
    const focusSearch=(event:KeyboardEvent)=>{
      if (event.ctrlKey&&event.key.toLowerCase()==="k"){event.preventDefault();search.current?.focus();}
    };
    window.addEventListener("keydown",focusSearch);
    return ()=>window.removeEventListener("keydown",focusSearch);
  },[]);
  useEffect(()=>{
    if(!isTauri()){setError("Open the Windows app to enable recording.");return;}
    let mounted=true;
    const refresh=()=>invoke<Status & {local:boolean;history:boolean;model?:string;shortcut?:string}>("status").then(s=>{
      if(!mounted)return;
      if(s.armed){setLocal(s.local);setHistory(s.history);if(s.model)setModel(s.model);if(s.shortcut)setShortcut(s.shortcut);}
      setState(s);
    }).catch(e=>{if(mounted)setError(String(e));});
    refresh();
    const timer=setInterval(refresh,200);
    return ()=>{mounted=false;clearInterval(timer);};
  },[]);
  const toggle=()=>{setError("");invoke<Status>("toggle",{key,tone,dictionary:"",vocabulary:terms,local,history,model,shortcut,microphone:microphone||null}).then(s=>{setKey("");setState(s)}).catch(e=>setError(String(e)))};
  const clear=()=>invoke<Status>("clear").then(s=>{setState(s);setKey("")}).catch(e=>setError(String(e)));
  const copyLast=()=>navigator.clipboard.writeText(state.result)
    .then(()=>setCopyStatus("Copied."))
    .catch(()=>setCopyStatus("Could not copy. Select the transcript and press Ctrl+C."));
  const hasNotice=!state.recording&&!state.busy&&state.message
    && !["Shortcut off.","Ready in external editors."].includes(state.message);
  const locked=state.armed||state.busy;
  const missingMic=Boolean(microphone&&inputs&&!inputs.devices.includes(microphone));
  const canTestMic=Boolean(inputs&&(microphone?!missingMic:inputs.default))&&!state.recording&&!state.busy;
  const testMicButton=<button className="control" disabled={!canTestMic} onClick={()=>setMicOpen(true)}>Test mic</button>;
  const status=state.recording ? state.ready?"Ready to release":"Listening…" : state.busy?"Processing…" : state.armed?"Enabled":"Paused";
  const generalRows=[
    show("General","Dictation shortcut keyboard right ctrl fn f13")&&<Row key="shortcut" name="Dictation shortcut" icon="Key" keycap><select value={shortcut} onChange={e=>setShortcut(e.target.value)}>
      <option value="ctrl">Right Ctrl</option><option value="fn">F13</option>
    </select></Row>,
    show("General","Shortcut mode hold push to talk")&&<div className="row" key="mode"><span className="row-label"><Icon name="Hold"/>Shortcut mode</span><span className="row-value">Hold to dictate</span></div>,
    show("General","Shortcut side right ctrl f13")&&<div className="row" key="side"><span className="row-label"><Icon name="Side"/>Shortcut side</span><span className="row-value">{shortcut==="fn"?"Keyboard mapping":"Right"}</span></div>,
    show("General","Language English automatic")&&<div className="row" key="language"><span className="row-label"><Icon name="Language"/>Language</span><span className="row-value">{local?"English":"Auto detect"}</span></div>,
    show("General","Speech model parakeet whisper base tiny offline model")&&<Row key="model" name="Speech model" icon="Voice">{local?<select value={model} onChange={e=>setModel(e.target.value)}>
      {Object.entries(modelNames).map(([id,name])=><option key={id} value={id}>{name}</option>)}
    </select>:<span>Whisper Large V3 Turbo</span>}</Row>,
  ].filter(Boolean);
  const outputRows=[
    show("Output","Cleanup grammar punctuation transcription")&&<Row key="cleanup" name="Grammar cleanup" icon="Output"><select value={tone} onChange={e=>setTone(e.target.value)}>
      <option value="neutral">Grammar and punctuation</option><option value="raw">Transcription only</option>
    </select></Row>,
    show("Output","Vocabulary protected terms names spelling misheard")&&<div className="row" key="words"><span className="row-label"><Icon name="Voice"/>Vocabulary</span><button className="control" disabled={locked} onClick={()=>setVocabularyOpen(true)}>{terms.length?`Edit vocabulary (${terms.length})`:"Edit vocabulary"}</button></div>,
    show("Output","Save transcripts history")&&<Row key="save" name="Save transcripts on this PC" icon="History"><input type="checkbox" checked={history} onChange={e=>setHistory(e.target.checked)}/></Row>,
  ].filter(Boolean);
  const engineRows=[
    show("General","Speech recognition offline cloud groq processing")&&<Row key="recognition" name="Recognition" icon="Privacy"><select value={local?"local":"cloud"} onChange={e=>{setLocal(e.target.value==="local");setKey("");setError("")}}>
      <option value="local">Offline</option><option value="cloud">Groq cloud</option>
    </select></Row>,
    !local && show("General","Groq API key")&&<Row key="key" name="Groq API key" icon="Key"><input type="password" autoComplete="off" value={key} onChange={e=>setKey(e.target.value)} placeholder={state.configured?"Key loaded":"Enter your key"}/></Row>,
  ].filter(Boolean);
  return <main className="shell">
    <aside className="sidebar">
      <div className="search"><Icon name="Search"/><input ref={search} value={query} onChange={e=>setQuery(e.target.value)} onKeyDown={e=>{if(e.key==="Escape")setQuery("")}} aria-label="Search settings" placeholder="Search settings"/><kbd>Ctrl+K</kbd></div>
      <nav aria-label="Lexical">
        {(["General","Output","History"] as Page[]).map(tab=><button key={tab} aria-current={!term&&page===tab?"page":undefined} onClick={()=>go(tab)}><Icon name={tab}/>{tab}</button>)}
      </nav>
      <div className="identity"><span className="identity-app"><img src={lexicalIcon} alt=""/><strong>Lexical</strong></span><span className="privacy"><i/>{local?"Offline":"Groq cloud"}</span></div>
    </aside>
    <div className="workspace">
      {!term&&page==="History"?<History revision={state.result_revision??0} onOutput={()=>go("Output")}/>:<>
      <header><h1>{term?"Search settings":page}</h1></header>
      <div className="content" key={term?"search":page}>
        {error&&<p className="notice" role="alert">{error}</p>}
        {!term&&page==="General"&&<>
          <h2>Status</h2>
          <div className="group status-row">
            <span className={state.armed?"status-dot on":"status-dot"} aria-hidden="true"/>
            <div className="status-copy" role="status">
              <strong>{status}</strong>
              <p>{state.recording||state.busy?state.message:state.armed?<>Ready anywhere · Hold <kbd>{keyLabel}</kbd> to dictate</>:"Enable the shortcut to dictate into any app."}</p>
            </div>
            <button className="control" disabled={!state.available||state.busy} onClick={toggle}>{state.armed?"Pause dictation":"Enable dictation"}</button>
          </div>
          {hasNotice&&<div className="dictation-notice" role="status">
            <p>{state.message}</p>
            {state.result&&state.delivery_failed&&<button className="control" onClick={copyLast}>Copy last transcript</button>}
            {state.delivery_failed&&copyStatus&&<small>{copyStatus}</small>}
          </div>}
        </>}
        {generalRows.length>0&&<section className="settings-section general-controls">{term&&<h2>General</h2>}<fieldset className="group" disabled={locked}>{generalRows}</fieldset>
          {shortcut==="fn"&&!term&&<p className="hint">Map Fn to F13 in your keyboard settings if supported.</p>}
          {!state.armed&&state.configured&&!term&&<button className="clear" onClick={clear}>Forget key and transcript</button>}
        </section>}
        {outputRows.length>0&&<section className="settings-section"><h2>{term?"Output":"Text and history"}</h2><fieldset className="group" disabled={locked}>{outputRows}</fieldset></section>}
        {locked&&(generalRows.length>0||outputRows.length>0||engineRows.length>0)&&<p className="hint">Pause dictation to change settings.</p>}
        {!term&&page==="General"&&<section className="settings-section">
          <h2>Quick actions</h2>
          <div className="group">
            <button className="action-row row" onClick={()=>{setTested(false);setGuide(true);requestAnimationFrame(()=>document.getElementById("setup-guide")?.scrollIntoView({block:"nearest"}));}}>
              <Icon name="Guide"/><span><strong>Try a dictation</strong><small>Practice using the shortcut in an editor.</small></span><span className="chevron" aria-hidden="true">›</span>
            </button>
            <button className="action-row row" onClick={()=>go("Output")}>
              <Icon name="Output"/><span><strong>Manage vocabulary and cleanup</strong><small>Set protected terms and grammar preferences.</small></span><span className="chevron" aria-hidden="true">›</span>
            </button>
            <button className="action-row row" onClick={()=>go("History")}>
              <Icon name="History"/><span><strong>View dictation history</strong><small>Review transcripts saved on this PC.</small></span><span className="chevron" aria-hidden="true">›</span>
            </button>
          </div>
        </section>}
        {show("General","Audio microphone system default")&&<section className="settings-section">
          <h2>Audio</h2><div className="group">
            <Row name="Microphone" icon="Device"><select aria-label="Microphone" disabled={locked||!inputs} value={microphone} onChange={e=>setMicrophone(e.target.value)}>
              <option value="">{inputs?.default?`Default · ${inputs.default}`:"System default"}</option>
              {missingMic&&<option value={microphone}>{microphone} (unavailable)</option>}
              {inputs?.devices.map(device=><option value={device} key={device}>{device}</option>)}
            </select></Row>
            <div className="row"><span className="row-label"><Icon name="Voice"/>Input level</span><span className="row-value">{testMicButton}</span></div>
          </div>
          {missingMic&&<p className="hint">The selected microphone is unavailable. {state.armed?"Pause dictation to choose another.":"Choose a different input or the Windows default."}</p>}
          {!inputs?.default&&inputs&&inputs.devices.length===0&&<p className="hint">No microphone found. Check Windows Sound settings.</p>}
        </section>}
        {engineRows.length>0&&<section className="settings-section"><h2>Processing</h2><fieldset className="group" disabled={locked}>{engineRows}</fieldset></section>}
        {term&&generalRows.length===0&&outputRows.length===0&&engineRows.length===0&&!show("General","Audio microphone system default")&&<p>No settings found.</p>}
        {!term&&page==="General"&&<>
          {guide?<aside id="setup-guide" className="group guide">
            <section><h2>{tested?"First dictation complete":"Try your first dictation"}</h2><button className="clear" onClick={finishGuide}>{tested?"Done":"Skip"}</button></section>
            {tested?<p>Check the text in Notepad.</p>:<ol>
              <li>Choose a microphone and check the level. {testMicButton}</li>
              <li>{state.armed?"Dictation enabled":"Enable dictation above"}</li>
              <li>Put the cursor in a blank Notepad document</li>
              <li>Hold <kbd>{keyLabel}</kbd>, say “This is a test,” and release</li>
            </ol>}
          </aside>:<button className="clear help" onClick={()=>{setTested(false);setGuide(true)}}>Show setup guide</button>}
          {(state.recording?state.preview:state.result)&&<article className="group guide">
            <section><h2>{state.recording?"Live draft":"Last transcript"}</h2>{!state.recording&&<div className="icon-actions">
              <button className="clear" onClick={copyLast}>Copy transcript</button>
              <button className="clear" onClick={clear}>Clear</button>
            </div>}</section>
            {!state.recording&&!state.delivery_failed&&copyStatus&&<p role="status">{copyStatus}</p>}
            <textarea aria-label={state.recording?"Live draft":"Last transcript"} readOnly rows={3} value={(state.recording?state.preview:state.result)??""} onFocus={e=>e.target.select()}/>
          </article>}
        </>}
      </div>
      </>}
    </div>
    {micOpen&&<MicTest device={microphone} name={microphone||inputs?.default||"System default"} status={state} onClose={()=>setMicOpen(false)}/>}
    {vocabularyOpen&&<Vocabulary terms={terms} onClose={()=>setVocabularyOpen(false)} onSave={next=>{
      try {
        localStorage.setItem("winflow.vocabulary.v1",JSON.stringify(next));
        setTerms(next);
        setVocabularyOpen(false);
      } catch {setError("Could not save vocabulary on this PC.");setVocabularyOpen(false);}
    }}/>}
  </main>;
}
createRoot(document.getElementById("root")!).render(<App/>);
