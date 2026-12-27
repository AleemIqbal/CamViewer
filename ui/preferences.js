// Local storage and camera siren preferences.
(() => {
const make=(tag,props={},...children)=>{
  const node=Object.assign(document.createElement(tag),props);
  node.append(...children);
  return node;
};
const note=text=>make("p",{className:"note",textContent:text});
const button=(text,onclick,className="")=>make("button",{type:"button",textContent:text,onclick,className});
const row=(...items)=>make("div",{className:"row"},...items);
const icon=name=>{
  const svg=document.createElementNS("http://www.w3.org/2000/svg","svg");
  const use=document.createElementNS(svg.namespaceURI,"use");
  use.setAttribute("href","#i-"+name);
  svg.setAttribute("aria-hidden","true");
  svg.append(use);
  return svg;
};
let dispose=()=>{};
function close(){dispose();dispose=()=>{}}
function storage(){
  const box=make("div",{className:"locationBox"},note("Checking storage…"));
  const message=note("");
  message.setAttribute("role","status");
  const problem=e=>{message.textContent=e.message;message.className="note spaceLow"};
  async function run(work){
    box.inert=true;
    try{await work()}catch(e){problem(e)}finally{box.inert=false}
  }
  function show(s){
    message.className="note";
    message.textContent="Future clips use this folder. Previous clips stay where they are and remain in Playback while connected.";
    const status=note(!s.available?"Drive unavailable. Reconnect it or choose another folder.":
      s.free===null?"Free space unavailable":(s.free/1e9).toFixed(2)+" GB free"+(s.free<1e9?" · Motion recording paused below 1 GB":""));
    if(!s.available || (s.free!==null && s.free<1e9))status.classList.add("spaceLow");
    const editor=make("div",{className:"draft",hidden:true});
    const path=s.desktop?make("input",{type:"text",placeholder:"Full path to an existing folder",autocomplete:"off"}):make("select");
    const subfolder=make("input",{type:"text",maxLength:60,placeholder:"Optional subfolder"});
    path.setAttribute("aria-label",s.desktop?"Parent folder":"Storage volume");
    subfolder.setAttribute("aria-label","Optional subfolder");
    if(!s.desktop)s.roots.forEach((p,i)=>path.add(new Option(i===0?"Internal app storage":i===1?"Device media storage":"Additional volume "+i,p)));
    const destination=note("");
    const showPath=()=>{
      const base=path.value.trim().replace(/[\\/]+$/,"");
      const sub=!s.desktop && subfolder.value.trim()?"/"+subfolder.value.trim():"";
      destination.textContent=base?"Save to "+(base===s.path||base.endsWith("CamViewer Recordings")?base:base+sub+(s.desktop && !mac?"\\":"/")+"CamViewer Recordings"):"CamViewer creates a dedicated CamViewer Recordings folder here.";
    };
    path.oninput=subfolder.oninput=showPath;
    const save=body=>run(async()=>{
      const saved=await api("/api/storage",body);
      show(saved);
      toast("Recording location saved");
      document.dispatchEvent(new Event("recordings-changed"));
    });
    const choose=button("Change folder",()=>{
      editor.hidden=false;choose.hidden=true;showPath();path.focus();
    });
    const browse=button("Browse…",()=>run(async()=>{
      const result=await api("/api/storage/browse",{});
      if(result.path){path.value=result.path;showPath()}
    }));
    const actions=row(choose);
    if(!s.default)actions.append(button("Use default",()=>save({default:true})));
    const cancel=button("Cancel",()=>show(s));
    editor.append(path,s.desktop?browse:subfolder,destination,row(button("Save location",()=>save({path:path.value.trim(),subfolder:subfolder.value.trim()}),"btn"),cancel));
    box.replaceChildren(make("strong",{textContent:s.path}),status,actions,editor,message);
  }
  api("/api/storage").then(show,e=>{box.replaceChildren(message);problem(e)});
  return box;
}

// PCM at the exact rate used by the camera talk channel. Only Save stores
// a recording. Preview never contacts the camera or opens the talk channel.
const decode=text=>new Int16Array(Uint8Array.from(atob(text),c=>c.charCodeAt(0)).buffer);
function encode(pcm){
  const bytes=new Uint8Array(pcm.buffer,pcm.byteOffset,pcm.byteLength);
  let text="";
  for(let i=0;i<bytes.length;i+=16384)text+=String.fromCharCode(...bytes.subarray(i,i+16384));
  return btoa(text);
}
function siren(){
  let alive=true,library,player,session,draft;
  const summary=make("p",{className:"sirenCaption",textContent:"Loading sounds…"});
  const grid=make("div",{className:"soundList"});
  const box=make("section",{className:"group"},make("h4",{textContent:"Camera siren"}),summary,grid);
  const feedback=note("Record up to 15 seconds with this device’s microphone.");
  feedback.setAttribute("role","status");
  const time=make("output",{textContent:"0.0 / 15 s"});
  const meter=make("canvas",{width:640,height:64});
  meter.setAttribute("aria-label","Recording waveform");
  function waveform(samples){
    const ctx=meter.getContext("2d");
    ctx.clearRect(0,0,meter.width,meter.height);
    ctx.fillStyle="#43515b";ctx.fillRect(0,31,640,2);
    ctx.fillStyle="#ffba59";
    const step=Math.max(1,Math.ceil(samples.length/160));
    for(let i=0;i<samples.length;i+=step){
      let peak=0;
      for(let j=i;j<Math.min(samples.length,i+step);j++)peak=Math.max(peak,Math.abs(samples[j]));
      const h=Math.max(1,Math.min(31,peak/650));
      ctx.fillRect(Math.floor(i/step)*4,32-h,2,2*h);
    }
  }
  function stopPreview(){
    const p=player;
    if(!p)return;
    player=null;
    p.ctx.close().catch(()=>{});
    p.control.replaceChildren(...p.label);
    p.control.setAttribute("aria-label",p.alt);
  }
  async function preview(control,id){
    const same=player?.control===control;
    stopPreview();
    if(same || session)return;
    let p;
    try{
      p=player={control,ctx:new AudioContext(),label:[...control.childNodes],alt:control.getAttribute("aria-label")};
      control.replaceChildren(icon("stop"));
      control.setAttribute("aria-label","Stop preview");
      await p.ctx.resume();
      const samples=id?decode((await api("/api/sirens/preview?id="+encodeURIComponent(id))).pcm):draft;
      if(player!==p)return;
      const buffer=p.ctx.createBuffer(1,samples.length,8000);
      const values=buffer.getChannelData(0);
      for(let i=0;i<samples.length;i++)values[i]=samples[i]/32768;
      const source=p.ctx.createBufferSource(),volume=p.ctx.createGain();
      source.buffer=buffer;volume.gain.value=.35;
      source.connect(volume).connect(p.ctx.destination);
      source.onended=()=>{if(player===p)stopPreview()};
      source.start();
    }catch(e){if(player===p){stopPreview();toast(e.message)}}
  }
  async function load(){
    const data=await api("/api/sirens");
    if(!alive)return;
    library=data;
    const choice=data.sounds.find(s=>s.id===data.selected);
    summary.textContent=data.name+" · "+(choice?.name||"Sound unavailable. Select a new siren.")+" · Manual and automatic person siren";
    const nodes=data.sounds.map(sound=>{
      const pick=button("",()=>action(async()=>{
        await api("/api/sirens/select",{camera:data.camera,id:sound.id});
        await load();toast("Selected "+sound.name);
      }),"pickSound");
      pick.setAttribute("aria-pressed",sound.id===data.selected);
      pick.setAttribute("aria-label",sound.name);
      pick.append(make("span",{},sound.name,make("small",{textContent:sound.detail+(sound.ms?" · "+(sound.ms/1000).toFixed(1)+"s":"")})));
      const tile=make("div",{className:"soundTile"},pick);
      if(sound.id!=="camera"){
        const listen=button("",()=>preview(listen,sound.id),"audition");
        listen.append(icon("play"));
        listen.setAttribute("aria-label","Preview "+sound.name+" on this device");
        tile.append(listen);
      }
      if(sound.custom){
        const remove=button("",()=>{
          if(confirm("Delete the saved voice recording “"+sound.name+"”?"))action(async()=>{
            await api("/api/sirens/delete",{id:sound.id});await load();
          });
        },"forgetSound");
        remove.setAttribute("aria-label","Delete "+sound.name);remove.append(icon("close"));tile.append(remove);
      }
      return tile;
    });
    grid.replaceChildren(...nodes);
  }
  async function action(fn){
    stopPreview();box.inert=true;
    try{await fn()}catch(e){toast(e.message);feedback.textContent=e.message}finally{box.inert=false}
  }
  const name=make("input",{placeholder:"Name your siren",maxLength:40,autocomplete:"off"});
  name.setAttribute("aria-label","Siren name");
  const audition=button("Preview",()=>preview(audition));
  audition.setAttribute("aria-label","Preview voice recording");
  const save=button("Save sound",()=>action(async()=>{
    const {id}=await api("/api/sirens/save",{name:name.value.trim(),pcm:encode(draft)});
    clearDraft();
    await load();
    const label=library.sounds.find(s=>s.id===id)?.name;
    feedback.textContent="Saved “"+label+"”. Select it above to use it.";
    toast("Sound saved. Select it to use it.");
  }),"btn");
  const edit=make("div",{className:"draft",hidden:true},name,row(audition,save,button("Discard",clearDraft)));
  const record=button("Record voice",()=>session?finish():recordVoice());
  const capture=make("div",{className:"voiceBox"},row(record,make("span",{className:"spacer"}),time),meter,edit,feedback);
  box.append(make("h4",{textContent:"Record a custom siren"}),capture,
    note("Tap a sound name to select it for the next alarm. Play previews here only. Custom sounds loop through Speak and require a compatible camera. The camera’s own motion alarm keeps its built-in sound."));
  function clearDraft(){
    stopPreview();draft=null;edit.hidden=true;name.value="";record.hidden=false;
    feedback.textContent="Record up to 15 seconds with this device’s microphone.";
    time.textContent="0.0 / 15 s";waveform([]);
  }
  function finish(reason=""){
    const s=session;if(!s)return;
    session=null;clearTimeout(s.timeout);
    if(s.node)s.node.port.onmessage=null;
    s.stream?.getTracks().forEach(t=>t.stop());
    s.ctx.close().catch(()=>{});
    record.textContent="Record voice";record.classList.remove("hot");grid.inert=false;
    if(!alive)return;
    if(reason || s.length<4000){
      clearDraft();feedback.textContent=reason || "Record at least half a second.";
      return;
    }
    draft=s.pcm.slice(0,s.length);waveform(draft);
    edit.hidden=false;record.hidden=true;
    feedback.textContent="Preview your recording before saving it on this device.";
  }
  async function recordVoice(){
    stopPreview();
    if(!navigator.mediaDevices?.getUserMedia){feedback.textContent="Microphone unavailable.";return}
    let s;
    try{
      s=session={ctx:new AudioContext(),pcm:new Int16Array(120000),length:0};
      grid.inert=true;record.textContent="Cancel";
      feedback.textContent="Waiting for microphone access…";
      s.timeout=setTimeout(()=>finish("Microphone request timed out."),45000);
      await s.ctx.resume();
      await s.ctx.audioWorklet.addModule("/mic.js");
      if(s!==session)return;
      const stream=await navigator.mediaDevices.getUserMedia({audio:{channelCount:1,echoCancellation:true,noiseSuppression:true}});
      if(s!==session){stream.getTracks().forEach(t=>t.stop());return}
      s.stream=stream;
      const node=s.node=new AudioWorkletNode(s.ctx,"mic-frames");
      stream.getAudioTracks()[0].onended=()=>{if(s===session)finish("Microphone disconnected.")};
      node.onprocessorerror=()=>{if(s===session)finish("Microphone processor stopped.")};
      node.port.onmessage=({data})=>{
        if(s!==session)return;
        const part=data.subarray(0,s.pcm.length-s.length);
        s.pcm.set(part,s.length);s.length+=part.length;
        time.textContent=(s.length/8000).toFixed(1)+" / 15 s";
        waveform(s.pcm.subarray(0,s.length));
        if(s.length===s.pcm.length)finish();
      };
      s.ctx.createMediaStreamSource(stream).connect(node);node.connect(s.ctx.destination);
      clearTimeout(s.timeout);s.timeout=setTimeout(()=>finish(),15500);
      feedback.textContent="Recording on this device…";record.textContent="Stop recording";record.classList.add("hot");
    }catch(e){
      const message=e.name==="NotAllowedError"?"Allow microphone access to record a siren.":e.message;
      if(session===s && s)finish(message);else if(alive && !s)feedback.textContent=message;
    }
  }
  const hide=()=>{if(document.hidden){stopPreview();finish()}};
  document.addEventListener("visibilitychange",hide);
  dispose=()=>{alive=false;stopPreview();finish();document.removeEventListener("visibilitychange",hide)};
  waveform([]);load().catch(e=>summary.textContent=e.message);
  return box;
}
window.addEventListener("pagehide",close);
window.camPrefs={storage,siren,close};
})();
