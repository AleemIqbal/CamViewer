// Playback and Events pages, the clip player, and the Recents strip on the live page.
(() => {
const make = (tag, props={}, ...children) => {
  const node = Object.assign(document.createElement(tag),props);
  node.append(...children);
  return node;
};
const isCloud = name => /^cloud_/.test(name), isCard = name => /^card_/.test(name);
const parts = name => {
  name=name.replace(/^(?:pc:|drive:[\w-]+:)/,"");
  if (isCard(name)) {
    const [,,start,from] = name.split("_"), at = new Date(+start+from*1000);
    return {day:iso(at),clock:[at.getHours(),at.getMinutes(),at.getSeconds()].map(n => String(n).padStart(2,"0")).join(":")};
  }
  if (isCloud(name)) {
    const [,,,d,t] = name.split("_");
    return {day:[d.slice(0,4),d.slice(4,6),d.slice(6)].join("-"),clock:t.match(/../g).join(":")};
  }
  const [,day,clock] = name.replace(/\.\w+$/,"").split("_"); return {day,clock:clock.replaceAll("-",":")}; };
const iso = d => [d.getFullYear(),d.getMonth()+1,d.getDate()].map(n => String(n).padStart(2,"0")).join("-");
function dayName(day) {
  const now = new Date(), before = new Date(now.getFullYear(),now.getMonth(),now.getDate()-1);
  if (day===iso(now)) return "Today";
  if (day===iso(before)) return "Yesterday";
  const [y,m,d] = day.split("-").map(Number);
  return new Date(y,m-1,d).toLocaleDateString("en-GB",{weekday:"short",day:"numeric",month:"short",year:"numeric"});
}
const clipTitle = clip => dayName(parts(clip.name).day)+", "+parts(clip.name).clock;
const kind = clip => clip.motion ? "Motion" : "Recording";
const megabytes = clip => (clip.size/1048576).toFixed(1)+" MB";

// ---------- pages ----------
const PAGES = ["live","grid","playback","events","health"];
let lastPage = "live";
let page = "live", clips = [], failure = "", chosen = null;
function route() {
  const [name,clip] = location.hash.slice(1).split("/");
  const next = PAGES.includes(name) ? name : "live";
  const moved = next!==page;
  page = next;
  document.body.dataset.page = page;
  for (const p of PAGES.slice(1)) $("#"+p+"Page").hidden = p!==page;
  for (const a of document.querySelectorAll(".rail a")) {
    a.hash==="#"+page ? a.setAttribute("aria-current","page") : a.removeAttribute("aria-current");
  }
  document.title = (page==="live" ? "" : page[0].toUpperCase()+page.slice(1)+" · ")+"CamViewer";
  if (moved) {
    scrollTo(0,0);
    if (page==="grid" || lastPage==="grid") { hasFrame = false; updateVideo(); startStream(); }
    lastPage = page;
    document.dispatchEvent(new Event("page"));
  }
  if (page==="playback") {
    const wanted = clip ? decodeURIComponent(clip) : null;
    if (wanted!==chosen) { chosen = wanted; wanted ? play(wanted) : idle(); }
    if(wanted?.startsWith("drive:")){source="drive";if(!driveClips.length)loadDrive()}
    else if(wanted?.startsWith("pc:")) {source="pc";if(!remote.length)loadPC()}
    else if(wanted && !isCard(wanted) && !isCloud(wanted))source="device";
    if (wanted && isCloud(wanted)) source = "cloud";
    if (wanted && isCard(wanted)) source = "card";
  } else { chosen = null; idle(); }
  if (page==="playback") api("/api/link").then(s=>$("#pcSource").hidden=!s.home).catch(()=>{});
  if (page==="playback" || page==="events") load(); else drawRecents();
}
const open = clip => { location.hash = "#playback/"+encodeURIComponent(clipKey(clip)); };
window.addEventListener("hashchange",route);

// ---------- clips ----------
let asked = 0;
document.addEventListener("recordings-changed",load);
async function load() {
  const mine = ++asked;
  try {
    const response = await fetch("/api/clips"), data = await response.json();
    if (mine!==asked) return;
    failure = response.ok ? "" : data.error || "Recordings are unavailable.";
    clips = data.clips || [];
    syncProtect();
  } catch {
    if (mine!==asked) return;
    failure = "Recordings are unavailable. Is CamViewer still running?";
  }
  draw();
}
function draw() { drawRecents(); drawPlayback(); drawEvents(); }
function picture(clip) {
  if(clip.drive)return make("span",{className:"driveBadge",textContent:"Drive"});
  if(clip.remote)return make("span",{className:"note",textContent:"PC"});
  const address = "/api/thumb?name="+encodeURIComponent(clip.name), image = make("img",{alt:"",loading:"lazy",src:address});
  image.onerror = async () => { image.onerror = () => image.remove(); if (await makeThumb(clip.name,address)) image.src = address+"&new"; else image.remove(); };
  return image;
}
/** Take a small picture from a recording once, one recording at a time, and keep it. */
let thumbs = Promise.resolve();
const made = new Map();
function makeThumb(name,address) {
  if (made.has(name)) return made.get(name);
  const job = thumbs.then(async () => {
    const v = make("video",{muted:true,preload:"auto",src:"/api/clip?name="+encodeURIComponent(name)});
    const event = type => new Promise((done,fail) => { v.addEventListener(type,done,{once:true}); v.addEventListener("error",fail,{once:true}); setTimeout(fail,6000); });
    try {
      await event("loadeddata");
      const there = event("seeked");
      v.currentTime = v.duration/3;
      await there;
      const c = make("canvas",{width:320,height:Math.round(320*v.videoHeight/v.videoWidth)});
      c.getContext("2d").drawImage(v,0,0,c.width,c.height);
      const picture = await new Promise(done => c.toBlob(done,"image/jpeg",.75));
      return (await fetch(address,{method:"POST",body:picture})).ok;
    } catch { return false; }
    finally { v.removeAttribute("src"); v.load(); }
  });
  thumbs = job;
  made.set(name,job);
  return job;
}
function card(clip) {
  const {day,clock} = parts(clip.name), b = make("button",{className:"clip"},picture(clip),
    make("span",{textContent:(page==="live" && day!==iso(new Date()) ? day.slice(5)+" " : "")+clock.slice(0,5)}));
  if (page==="live") {
    b.classList.toggle("motion",!!clip.motion);
    b.append(make("small",{textContent:kind(clip)}));
  }
  b.title = label(clip)+" · "+clipTitle(clip);
  if(page==="events")b.append(make("small",{textContent:label(clip)}));
  b.setAttribute("aria-label",b.title);
  b.onclick = () => open(clip);
  return b;
}
/** What stands in for a list when there is nothing to show. */
function blocked() {
  if (failure) return [make("p",{className:"note",textContent:failure}),make("button",{textContent:"Try again",onclick:load})];
  return null;
}
function byDay(list, item, className) {
  const days = Map.groupBy ? Map.groupBy(list,c => parts(c.name).day) :
    list.reduce((m,c) => { const d = parts(c.name).day; return m.set(d,[...(m.get(d) || []),c]); },new Map());
  return [...days].map(([day,some]) => make("section",{className:"day"},
    make("h3",{textContent:dayName(day)}),make("div",{className},...some.map(item))));
}

// ---------- recents ----------
function drawRecents() {
  const box = $("#recentList"), message = (text,label,run) =>
    [make("p",{className:"note",textContent:text}),...(label ? [make("button",{textContent:label,onclick:run})] : [])];
  const cards = clips.slice(0,12).map(card);
  if (failure) return box.replaceChildren(...message(failure,"Try again",load));
  if (motion.error) return box.replaceChildren(...message(motion.error));
  if (!motion.rules && !motion.on && !clips.some(c => c.motion)) return box.replaceChildren(...message("Save a clip on this device whenever something moves.","Turn on",
    () => saveMotion({on:true}).then(() => toast("Motion clips on"),e => toast(e.message))),...cards);
  box.replaceChildren(...(cards.length ? cards : message("No clips yet. The next movement will appear here.")));
}
let shown = "";
document.addEventListener("motion",() => {
  const now = [motion.on,motion.saved,motion.error,recording,current?.id].join();
  $("#recentsTitle").textContent = motion.saving ? "Saving clip…" : "Recents";
  $("#eventsState").textContent = motion.saving ? "Saving a clip now" : "";
  if (now===shown) return;
  shown = now;
  load();
});

// ---------- playback page ----------
let filter = "all", source = "device";
// One time axis per day. Keep the original timestamp and duration for seeking,
// even when an event is narrower than the minimum visible tick.
const timeline=$("#timeline"),timeDay=$("#timeDay"),timeZoom=$("#timeZoom");
let timed=[],origin=0,span=86400,dayKey="",pendingSeek=null;
const atSecond=name=>parts(name.replace(/^pc:/,"")).clock.split(":").reduce((n,v)=>60*n+Number(v),0);
const hhmm=t=>[Math.floor(t/3600),Math.floor(t/60)%60].map(n=>String(n).padStart(2,"0")).join(":");
const hasAI=c=>c.tags?.some(tag=>tag!=="Motion");
const label=c=>[c.protected?"Protected":"",c.tags?.join(" · ") || c.kind || kind(c),c.camera,c.count?c.count+(c.count===1?" person":" people"):"",c.seconds?Math.round(c.seconds)+"s":""].filter(Boolean).join(" · ");
const matches=(c,text)=>(label(c)+" "+clipTitle(c)).toLowerCase().includes(text.trim().toLowerCase());
const tone=c=>c.protected?"protected":hasAI(c)?"detected":c.motion||c.kind==="Alarm"?"movement":"recorded";
const clipKey=c=>(c.drive?"drive:"+c.drive+":":c.remote?"pc:":"")+c.name;
function setTimeline(list){
  timed=list;
  timeline.hidden=!list.length;
  if(!list.length)return;
  const days=[...new Set(list.map(c=>parts(c.name).day))].sort().reverse();
  const selected=list.find(c=>clipKey(c)===chosen);
  const key=source+"|"+chosen;
  const first=key!==dayKey;
  dayKey=key;
  const day=first && selected?parts(selected.name).day:days.includes(timeDay.value)?timeDay.value:days[0];
  timeDay.replaceChildren(...days.map(d=>new Option(dayName(d),d)));
  timeDay.value=day;
  if(first)centerTime(selected || list.find(c=>parts(c.name).day===day));else paintTime();
}
function centerTime(c){
  span=Number(timeZoom.value);
  origin=c?atSecond(c.name)-span/2:0;
  paintTime();
}
function paintTime(){
  origin=Math.min(86400-span,Math.max(0,Math.floor(origin/60)*60));
  $("#earlier").disabled=origin===0;$("#later").disabled=origin+span===86400;
  const day=timed.filter(c=>parts(c.name).day===timeDay.value);
  const lanes=new Map();
  const axis=make("div",{className:"axis"},make("span",{textContent:"Time"}),make("div",{},...[0,1,2,3,4].map(i=>make("span",{textContent:hhmm(origin+i*span/4)}))));
  const tracks=$("#timeTracks");
  tracks.replaceChildren(axis);
  for(const c of day){
    const key=c.camera || (c.remote?"Home PC":current?.name) || "Camera";
    if(!lanes.has(key)){
      const line=make("div",{className:"lane"});
      lanes.set(key,line);
      tracks.append(make("div",{className:"cameraTrack"},make("small",{textContent:key,title:key}),line));
    }
    const start=atSecond(c.name),length=Number(c.seconds)||1;
    if(start>=origin+span || start+length<=origin)continue;
    const b=make("button",{className:tone(c),title:parts(c.name).clock+" · "+label(c)});
    b.setAttribute("aria-label",b.title);
    b.style.left=Math.min(99.35,Math.max(0,(start-origin)/span*100))+"%";
    b.style.width=100*(Math.min(origin+span,start+length)-Math.max(start,origin))/span+"%";
    if(clipKey(c)===chosen)b.setAttribute("aria-current","true");
    const lane=lanes.get(key);
    b.onclick=e=>{
      const r=lane.getBoundingClientRect();
      const wanted=origin+span*(e.clientX-r.left)/r.width-start;
      const offset=e.detail && length*r.width/span>5 ? Math.min(length-.1,Math.max(0,wanted)):0;
      if(chosen===clipKey(c) && player.readyState){player.currentTime=offset;player.play().catch(()=>{});return}
      pendingSeek={name:clipKey(c),offset};open(c);
    };
    lane.append(b);
    if(chosen===clipKey(c))lane.append(make("i",{id:"playMark"}));
  }
  cursor();
}
function cursor(){
  const marker=$("#playMark");if(!marker || !chosen)return;
  marker.style.left=(atSecond(chosen)+(player.currentTime||0)-origin)/span*100+"%";
}
timeZoom.onchange=()=>centerTime(timed.find(c=>clipKey(c)===chosen && parts(c.name).day===timeDay.value)||timed.find(c=>parts(c.name).day===timeDay.value));
timeDay.onchange=timeZoom.onchange;
$("#earlier").onclick=()=>{origin-=span;paintTime()};
$("#later").onclick=()=>{origin+=span;paintTime()};
$("#followTime").onclick=e=>{const b=e.currentTarget;b.setAttribute("aria-pressed",b.getAttribute("aria-pressed")!=="true")};
let remote=[],pcError="",pcBusy=false;
let driveClips=[],driveError="",driveBusy=false,driveGeneration=0;
async function loadDrive(){
  if(driveBusy)return;
  const generation=driveGeneration;
  driveBusy=true;driveError="";drawPlayback();
  try{
    if(!(await api("/api/drive/status")).connected)throw Error("Connect your Google account to view backed up recordings.");
    const result=await api("/api/drive/clips");
    if(generation===driveGeneration){
      driveClips=result.clips;
      if(chosen?.startsWith("drive:") && player.error && driveClips.some(c=>clipKey(c)===chosen))play(chosen);
    }
  }catch(e){driveClips=[];driveError=e.message}
  finally{driveBusy=false;drawPlayback()}
}
document.addEventListener("drive-account",()=>{
  driveGeneration++;driveClips=[];
  if(chosen?.startsWith("drive:")){chosen=null;idle();location.hash="#playback"}
  if(source==="drive")loadDrive();
});
async function loadPC(){
  if(pcBusy)return;
  pcBusy=true;pcError="";drawPlayback();
  try{remote=(await api("/api/pc/clips")).clips.map(c=>({...c,remote:true}))}
  catch(e){remote=[];pcError=e.message}
  finally{pcBusy=false;drawPlayback()}
}
api("/api/link").then(s=>$("#pcSource").hidden=!s.home).catch(()=>{});
$("#refreshPc").onclick=()=>source==="drive"?loadDrive():loadPC();
$("#searchClips").oninput=()=>drawPlayback();
const protect=$("#protectClip");
function syncProtect(){
  const c=clips.find(c=>c.name===chosen);
  protect.hidden=!c;
  protect.textContent=c?.protected?"Unprotect":"Protect";
  protect.setAttribute("aria-pressed",!!c?.protected);
}
protect.onclick=async()=>{
  const c=clips.find(c=>c.name===chosen);
  if(!c)return;
  protect.disabled=true;
  try{await api("/api/protect",{name:c.name,protected:!c.protected});c.protected=!c.protected;syncProtect();draw();toast(c.protected?"Protected from automatic cleanup":"Protection removed")}
  catch(e){toast(e.message)}
  finally{protect.disabled=false}
};

for (const b of document.querySelectorAll("#clipSource button")) b.onclick = () => { source = b.value; if(source==="drive")loadDrive();else if(source==="pc" && !pcBusy)loadPC(); else drawPlayback(); };
window.showCloud = () => { source = "cloud"; location.hash==="#playback" ? drawPlayback() : location.hash = "#playback"; };

// Recordings on the memory card in the camera.
const sd = {asked:0,camera:null,busy:false,error:"",day:"",clips:[]};
async function openCard(day=sd.day || (chosen && isCard(chosen) ? parts(chosen).day : iso(new Date()))) {
  const mine = ++sd.asked;
  Object.assign(sd,{camera:current?.id ?? "",busy:true,error:"",day,clips:[]});
  drawCard();
  try {
    const {clips} = await api("/api/card/clips?day="+day);
    if (mine!==sd.asked) return;
    sd.clips = clips;
  } catch(e) {
    if (mine!==sd.asked) return;
    sd.error = e.message;
  }
  sd.busy = false;
  const pick = $("#cardHour"), before = pick.value, hours = [...new Set(sd.clips.map(c => parts(c.name).clock.slice(0,2)))];
  pick.replaceChildren(make("option",{value:"",textContent:"Any time"}),...hours.map(h => make("option",{value:h,textContent:h+":00 – "+h+":59"})));
  if (hours.includes(before)) pick.value = before;
  drawCard();
}
let drawnCard = null;
function drawCard() {
  if (page!=="playback" || source!=="card") return;
  drawnCard = sd.clips;
  setTimeline([]);
  const box = $("#clipList"), today = iso(new Date());
  $("#cardDay").value = sd.day;
  $("#cardDay").max = today;
  $("#cardAfter").disabled = sd.day>=today;
  $("#cardHour").hidden = !sd.clips.length;
  if (sd.busy) return box.replaceChildren(make("p",{className:"note",textContent:"Asking the camera for its recordings…"}));
  if (sd.error) return box.replaceChildren(make("p",{className:"note",textContent:sd.error}),make("button",{textContent:"Try again",onclick:() => openCard()}));
  if (!sd.clips.length) return box.replaceChildren(make("p",{className:"note",textContent:"The memory card has no recordings from this day."}));
  const hour = $("#cardHour").value, groups = new Map();
  for (const c of sd.clips) { const h = parts(c.name).clock.slice(0,2); if (!hour || h===hour) groups.set(h,[...(groups.get(h) || []),c]); }
  setTimeline([...groups.values()].flat());
  const row = clip => {
    const b = make("button",{className:"clipRow"},make("span",{},make("b",{textContent:parts(clip.name).clock}),
      make("small",{textContent:clock(clip.seconds)+" · "+clip.kind})));
    b.dataset.name = clipKey(clip);
    if (clipKey(clip)===chosen) b.setAttribute("aria-current","true");
    b.onclick = () => open(clip);
    return b;
  };
  box.replaceChildren(...[...groups].map(([h,some]) => make("section",{className:"day"},
    make("h3",{textContent:h+":00 · "+some.length+(some.length===1 ? " video" : " videos")}),make("div",{className:"clipRows plain"},...some.map(row)))));
  box.querySelector("[aria-current]")?.scrollIntoView({block:"nearest"});
}
const cardMove = by => { const d = new Date(sd.day+"T12:00"); d.setDate(d.getDate()+by); openCard(iso(d)); };
$("#cardBefore").onclick = () => cardMove(-1);
$("#cardAfter").onclick = () => cardMove(1);
$("#cardDay").onchange = () => { if ($("#cardDay").value) openCard($("#cardDay").value); else $("#cardDay").value = sd.day; };
$("#cardHour").onchange = () => { drawCard(); $("#clipList").scrollTop = 0; };
$("#cardAgain").onclick = () => openCard();
/** The recording that follows this one, so a long stretch plays on. */
function cardNext(name) {
  const [,camera,start,from,seconds] = name.split("_"), end = +start+(+from + +seconds)*1000;
  return sd.clips.filter(c => { const [,own,s,f] = c.name.split("_"), at = +s+f*1000; return own===camera && at>=end-2000 && at<=end+5000; }).pop();
}

// Videos the camera saved on V380's cloud.
const cloud = {asked:0,ready:false,busy:false,error:"",sign:false,day:"",clips:[]};
async function openCloud(fresh) {
  const mine = ++cloud.asked, now = () => mine===cloud.asked;
  Object.assign(cloud,{busy:true,ready:true,error:"",sign:false,clips:[]});
  drawCloud();
  try {
    if (fresh!=="day") {
      const v = await api("/api/v380");
      if (!now()) return;
      if (!v.signed_in) { cloud.sign = true; throw new Error("Sign in to V380 to see your cloud videos."); }
      const pick = $("#cloudCamera"), live = v.devices.find(d => d.id.toString(16).padStart(8,"0")===current?.id);
      const before = +pick.value || (chosen && isCloud(chosen) ? +chosen.split("_")[1] : 0) || live?.id || v.chosen || v.viewing;
      pick.replaceChildren(...v.devices.map(d => make("option",{value:d.id,textContent:d.name+" ("+d.id+")"})));
      if (v.devices.some(d => d.id===before)) pick.value = before;
      const {days} = await api("/api/cloud/days?camera="+pick.value);
      if (!now()) return;
      $("#cloudDay").replaceChildren(...days.map(d => make("option",{value:d,textContent:dayName(d)})));
      const wanted = chosen && isCloud(chosen) ? parts(chosen).day : cloud.day;
      if (days.includes(wanted)) $("#cloudDay").value = wanted;
    }
    cloud.day = $("#cloudDay").value;
    if (cloud.day) {
      const {clips} = await api("/api/cloud/clips?camera="+$("#cloudCamera").value+"&day="+cloud.day);
      if (!now()) return;
      cloud.clips = clips;
      const pick = $("#cloudHour"), before = pick.value, hours = [...new Set(clips.map(c => parts(c.name).clock.slice(0,2)))];
      pick.replaceChildren(make("option",{value:"",textContent:"Any time"}),...hours.map(h => make("option",{value:h,textContent:h+":00 – "+h+":59"})));
      if (hours.includes(before)) pick.value = before;
    }
  } catch(e) {
    if (!now()) return;
    cloud.error = e.message;
    if (/Sign in to V380/.test(e.message)) cloud.sign = true;
  }
  cloud.busy = false;
  drawCloud();
}
function drawCloud() {
  if (page!=="playback" || source!=="cloud") return;
  drawnCloud = cloud.clips;
  setTimeline([]);
  const box = $("#clipList"), some = $("#cloudDay").options.length>0;
  $("#cloudDay").hidden = $("#cloudHour").hidden = !some || cloud.sign;
  $("#cloudCamera").hidden = $("#cloudAgain").hidden = cloud.sign || !$("#cloudCamera").options.length;
  if (cloud.busy) return box.replaceChildren(make("p",{className:"note",textContent:"Getting the list from V380…"}));
  if (cloud.error) return box.replaceChildren(make("p",{className:"note",textContent:cloud.error}),
    cloud.sign ? make("button",{className:"btn",textContent:"Sign in to V380",onclick:() => window.setUpServer("v380",false)}) : make("button",{textContent:"Try again",onclick:() => openCloud()}));
  const hour = $("#cloudHour").value, list = cloud.clips.filter(c => !hour || parts(c.name).clock.startsWith(hour));
  if (!list.length) return box.replaceChildren(make("p",{className:"note",textContent:"V380 has no cloud videos for this camera."}));
  setTimeline(list);
  const row = clip => {
    const small = make("img",{alt:"",loading:"lazy",src:"/api/cloud/thumb?name="+encodeURIComponent(clip.name)});
    small.onerror = () => small.remove();
    const b = make("button",{className:"clipRow"},make("span",{className:"clip"},small),make("span",{},make("b",{textContent:parts(clip.name).clock}),
      make("small",{textContent:[clip.seconds ? clock(clip.seconds) : "",clip.size ? megabytes(clip) : ""].filter(Boolean).join(" · ")})));
    b.dataset.name = clipKey(clip);
    if (clipKey(clip)===chosen) b.setAttribute("aria-current","true");
    b.onclick = () => open(clip);
    return b;
  };
  const groups = new Map();
  for (const c of list) { const h = parts(c.name).clock.slice(0,2); groups.set(h,[...(groups.get(h) || []),c]); }
  box.replaceChildren(...[...groups].map(([h,some]) => make("section",{className:"day"},
    make("h3",{textContent:h+":00 · "+some.length+(some.length===1 ? " video" : " videos")}),make("div",{className:"clipRows"},...some.map(row)))));
  box.querySelector("[aria-current]")?.scrollIntoView({block:"nearest"});
}
$("#cloudCamera").onchange = () => { $("#cloudHour").value = ""; openCloud(); };
$("#cloudDay").onchange = () => { $("#cloudHour").value = ""; openCloud("day"); };
$("#cloudHour").onchange = () => { drawCloud(); $("#clipList").scrollTop = 0; };
$("#cloudAgain").onclick = () => openCloud();
document.addEventListener("v380",() => { cloud.ready = false; $("#cloudCamera").replaceChildren(); $("#cloudDay").replaceChildren(); drawPlayback(); });
for (const b of document.querySelectorAll("#clipFilter button")) b.onclick = () => { filter = b.value; drawPlayback(); };
$("#clipDay").onchange = () => drawPlayback();
$("#clearDay").onclick = () => { $("#clipDay").value = ""; drawPlayback(); };
function drawPlayback() {
  if (page!=="playback") return;
  for (const b of document.querySelectorAll("#clipSource button")) b.setAttribute("aria-pressed",b.value===source);
  const fromPC=source==="pc";
  const fromDrive=source==="drive";
  $("#refreshPc").hidden=!fromPC && !fromDrive;
  $("#searchClips").hidden=$("#clipFilter").hidden=$("#deviceDays").hidden=source!=="device" && !fromPC && !fromDrive;
  $("#cardPick").hidden = source!=="card";
  $("#cloudPick").hidden = source!=="cloud";
  if (source!=="card") drawnCard = null;
  else return sd.camera!==(current?.id ?? "") ? openCard() : (drawnCard!==sd.clips || !$("#clipList").firstChild) && drawCard();
  if (source==="cloud") return cloud.ready ? drawCloudOnce() : openCloud();
  drawnCloud = null;
  const day = $("#clipDay").value, box = $("#clipList"), stop = blocked();
  $("#clearDay").hidden = !day;
  for (const b of document.querySelectorAll("#clipFilter button")) b.setAttribute("aria-pressed",b.value===filter);
  if(fromPC && (pcBusy || pcError)){setTimeline([]);return box.replaceChildren(make("p",{className:"note",textContent:pcBusy?"Loading PC recordings…":pcError}))}
  if(fromDrive && (driveBusy || driveError || !driveClips.length)){
    setTimeline([]);
    const setup=make("button",{textContent:"Cloud backup settings",onclick:()=>window.openBackup()});
    return box.replaceChildren(make("div",{className:"driveEmpty"},
      make("p",{textContent:driveBusy?"Loading Google Drive…":driveError || "No video backups yet. You can back up a recording from Device."}),...(driveBusy?[]:[setup])));
  }
  if (stop && !fromPC && !fromDrive) {setTimeline([]);return box.replaceChildren(...stop)}
  const list = (fromDrive?driveClips:fromPC?remote:clips).filter(c => matches(c,$("#searchClips").value) && (filter==="all" || c.motion===(filter==="motion")) && (!day || parts(c.name).day===day));
  setTimeline(list);
  if (!list.length) return box.replaceChildren(make("p",{className:"note",
    textContent:fromPC?"No matching recordings on this PC.":fromDrive || clips.length ? "Nothing matches these filters." : "No recordings yet. Press Record on the Live page to make one."}));
  const at = box.scrollTop;
  box.replaceChildren(...byDay(list,clip => {
    const b = make("button",{className:"clipRow"},make("span",{className:"clip"},picture(clip)),
      make("span",{},make("b",{textContent:parts(clip.name).clock}),make("small",{textContent:[label(clip),megabytes(clip)].filter(Boolean).join(" · ")})));
    b.dataset.name = clipKey(clip);
    if (clipKey(clip)===chosen) b.setAttribute("aria-current","true");
    b.onclick = () => open(clip);
    return b;
  },"clipRows"));
  box.scrollTop = at;
}

/** The page redraws whenever a local clip arrives. The cloud list stays as it is, with its place and its pictures. */
let drawnCloud = null;
function drawCloudOnce() { if (drawnCloud!==cloud.clips || !$("#clipList").firstChild) drawCloud(); }

// ---------- events page ----------
$("#eventsSwitch").append(motionSwitch());
// Every copy of the two switches follows the saved setting.
document.addEventListener("motion",() => {
  for (const i of document.querySelectorAll("input[data-motion]")) if (!i.disabled) i.checked = motionState(i.dataset.motion);
});
function drawEvents() {
  if (page!=="events") return;
  const val=id=>$("#event"+id).value;
  const list=clips.filter(c=>{
    if(!c.motion || !matches(c,$("#searchEvents").value) || !matches(c,val("Kind")))return false;
    const {day,clock}=parts(c.name);
    return (!val("Day") || day===val("Day")) && (!val("From") || clock>=val("From")) &&
      (!val("To") || clock.slice(0,5)<=val("To")) && (c.count||0)>=+val("People") && (c.seconds||0)>=+val("Length");
  }),stop=blocked();
  $("#searchCount").textContent=list.length+" matching event"+(list.length===1?"":"s");
  $("#eventList").replaceChildren(...(stop || (list.length ? byDay(list,card,"clipGrid") : [make("p",{className:"note",
    textContent:clips.some(c=>c.motion) ? "No matching events." : motion.rules ? "Waiting for an AI event." : motion.on ? motion.people ? "No clips yet. People in the picture will appear here." : "No clips yet. Movement in the picture will appear here." : "Turn on motion clips to record movement automatically."})])));
  const alerts = window.motionHistory;
  $("#tabAlerts").hidden = !alerts.length;
  $("#alertList").replaceChildren(...alerts.map(a => make("figure",{},make("img",{src:a.image,alt:"Motion preview"}),
    make("figcaption",{textContent:a.time+" · "+a.area+"% changed"}))));
}
$("#eventSearch").oninput=drawEvents;
$("#resetEvents").onclick=()=>{
  for(const input of document.querySelectorAll("#eventSearch input,#eventSearch select"))input.value=input.type==="number"?"0":"";
  drawEvents();
};
function motionState(key) { return !!motion[key] && (key!=="people" || !!motion.on); }
/** Rows that follow the saved setting wherever they are shown. */
function motionRows(rows) {
  const both = make("div",{className:"motionRows"});
  for (const [key,title,hint,sure] of rows) {
    const row = make("div",{className:"setRow"}), input = make("input",{type:"checkbox",className:"switch",checked:motionState(key)});
    input.setAttribute("role","switch"); input.setAttribute("aria-label",title);
    input.dataset.motion = key;
    input.onchange = async () => {
      if (input.checked && sure && !confirm(sure)) { input.checked = false; return; }
      input.disabled = true;
      try { await saveMotion({[key]:input.checked}); } catch (e) { toast(e.message); }
      input.disabled = false;
      input.checked = motionState(key);
    };
    row.append(make("span",{className:"rowText"},make("b",{textContent:title}),make("small",{textContent:hint})),input);
    both.append(row);
  }
  return both;
}
function motionSwitch() { return motionRows([
  ["on","Save motion clips","Saved on this device only. The oldest are deleted after 5 GB."],
  ["people","People only","Saves a clip only when a person is moving. Pets, cars and shadows are ignored. Checked on this device; needs more battery and processor."]]); }
window.personSwitch = () => motionRows([
  ["highlight","Highlight people","Draws a box around each person in the live picture. Recordings and snapshots stay as they are."],
  ["siren","Siren while a person is in view","Sounds the camera’s siren until the person has gone. You can stop it on the live picture. CamViewer has to be running.",
    "The camera’s siren will sound by itself whenever anyone is in view, also you and your family. Turn it on?"]]);
window.motionSwitch = motionSwitch;

// ---------- player ----------
const player = $("#player"), seek = $("#seek"), button = $("#pause"), elapsed = $("#elapsed");
// Restore sound before the first clip starts. Changing the source (including
// Auto-next) keeps this player and leaves the live intercom alone.
const playbackVolume = $("#playbackVolume"), playbackMute = $("#playbackMute");
const audioKey = "cam-playback-audio";
let audible = 100;
try {
  const saved = JSON.parse(localStorage.getItem(audioKey));
  if (Number.isInteger(saved?.volume) && saved.volume>0 && saved.volume<=100) audible = saved.volume;
  player.volume = audible/100;
  player.muted = saved?.muted === true;
} catch {}
function showPlaybackVolume() {
  const value = Math.round(player.volume*100);
  if (value>0) audible = value;
  const muted = player.muted || !value;
  const level = muted ? 0 : value;
  playbackVolume.value = level;
  playbackVolume.style.setProperty("--progress",level+"%");
  playbackVolume.setAttribute("aria-valuetext",level+"%");
  $("#playbackLevel").textContent = level+"%";
  playbackMute.title = muted ? "Unmute playback" : "Mute playback";
  playbackMute.setAttribute("aria-label",playbackMute.title);
  playbackMute.classList.toggle("muted",muted);
  playbackMute.querySelector("use").setAttribute("href",muted ? "#i-muted" : "#i-listen");
}
playbackVolume.oninput = () => {
  player.volume = playbackVolume.valueAsNumber/100;
  player.muted = player.volume===0;
  showPlaybackVolume();
};
playbackMute.onclick = () => {
  const restore = player.muted || !player.volume;
  if (!player.volume) player.volume = audible/100;
  player.muted = !restore;
  showPlaybackVolume();
  savePlaybackVolume();
};
function savePlaybackVolume() {
  try { localStorage.setItem(audioKey,JSON.stringify({volume:audible,muted:player.muted || !player.volume})); } catch {}
}
playbackVolume.onchange = savePlaybackVolume;
player.onvolumechange = showPlaybackVolume;
showPlaybackVolume();
let resume;
const clock = s => Math.floor(s/60)+":"+String(Math.floor(s)%60).padStart(2,"0");
function idle() {
  player.pause();
  player.removeAttribute("src");
  player.load();
  $("#playerBox").dataset.state = "empty";
  $("#playerTitle").textContent = "";
}
function progress() {
  if (!player.duration || resume!==undefined) return;
  seek.value = player.currentTime;
  seek.style.setProperty("--progress",100*player.currentTime/player.duration+"%");
  elapsed.textContent = clock(player.currentTime)+" / "+clock(player.duration);
}
function play(name) {
  syncProtect();
  const pc=name.startsWith("pc:");
  const drive=name.startsWith("drive:");
  const query = drive?"?drive="+encodeURIComponent(name.split(":")[1]):"?name="+encodeURIComponent(pc?name.slice(3):name)+(pc?"&pc=1":"");
  $("#driveClip").hidden=drive;
  $("#playerBox").dataset.state = "open";
  $("#playerTitle").textContent = /^(pc:|drive:[\w-]+:)?(rec|motion|cloud|card)_/.test(name) ? clipTitle({name}) : "Recording";
  $("#downloadClip").href = "/api/download"+query;
  elapsed.textContent = "";
  seek.value = 0;
  seek.disabled = true;
  resume = undefined;
  for (const b of document.querySelectorAll(".clipRow")) b.dataset.name===name ? b.setAttribute("aria-current","true") : b.removeAttribute("aria-current");
  const far = isCloud(name) ? "cloud" : isCard(name) ? "card" : "";
  $("#keepClip").hidden = !far;
  $("#keepClip").disabled = false;
  $("#keepClip").textContent = "Save to this device";
  if (!far) {
    player.src = "/api/clip"+query;
    return player.play().catch(() => {});
  }
  // V380's servers and memory cards are slow: say so, instead of a player that seems stuck.
  player.pause();
  player.removeAttribute("src");
  player.load();
  const waiting = far==="card" ? "Getting the video from the camera…" : "Getting the video from V380…";
  elapsed.textContent = waiting;
  const ask = far==="card" && setInterval(async () => {
    if (chosen!==name) return clearInterval(ask);
    const {percent} = await api("/api/card/progress?name="+encodeURIComponent(name)).catch(() => ({}));
    if (percent && chosen===name && elapsed.textContent.startsWith(waiting)) elapsed.textContent = waiting+" "+percent+"%";
  },1000);
  api("/api/"+far+"/fetch",{name}).finally(() => clearInterval(ask)).then(() => {
    if (chosen!==name) return;
    player.src = "/api/clip"+query;
    player.play().catch(() => {});
  },e => { if (chosen===name) elapsed.textContent = e.message; });
}
// Capture the clip at click time so Auto-next cannot export the next video.
const driveButton=$("#driveClip"), driveDialog=$("#driveDialog");
let exportName;
driveButton.onclick=()=>{
  if(!chosen || driveButton.disabled)return;
  exportName=chosen;
  $("#driveName").textContent=$("#playerTitle").textContent+" · "+exportName.replace(/^pc:/,"");
  $("#driveInstructions").textContent=window.phone?.saveDrive?
    "Open the location menu in the file picker, select Google Drive, choose your account and folder, then tap Save. If Drive is missing, install it and sign in.":
    "Choose a folder under Google Drive → My Drive. Use Drive for desktop and sign in first. A folder outside Google Drive will only save a local copy.";
  $("#driveChoose").textContent=window.phone?.saveDrive?"Choose location":"Choose folder";
  $("#driveDirect").hidden=true;
  $("#driveSetup").hidden=false;
  const selected=exportName;
  api("/api/drive/status").then(s=>{
    if(selected!==exportName || !driveDialog.open)return;
    const local=/^(motion|rec)_/.test(selected);
    if(s.connected && local){
      $("#driveDirect").hidden=false;
      $("#driveDirect").textContent="Back up to "+s.email;
      $("#driveInstructions").textContent="Queue this video for direct upload to Google Drive. Your backup schedule and speed limit apply. You can also save a copy using the folder picker.";
    }else if(s.connected){
      $("#driveInstructions").textContent+=" For direct backup, first save a copy on this device.";
    }
  }).catch(()=>{});
  driveDialog.showModal();
};
$("#driveSetup").onclick=()=>{driveDialog.close();window.openBackup()};
$("#driveDirect").onclick=async()=>{
  const selected=exportName;
  try{
    const r=await api("/api/drive/queue",{name:selected});
    driveDialog.close();
    toast(r.complete?"This recording has already been backed up.":"Queued for Google Drive. Check Cloud backup for progress.");
  }catch(e){toast(e.message)}
};
$("#driveCancel").onclick=()=>driveDialog.close();
window.driveExportDone=status=>{
  driveButton.disabled=false;
  driveButton.querySelector("span").textContent="Google Drive";
  driveButton.title="Save to Google Drive";
  if(status==="saved")toast("Copy saved to the selected folder. Check Drive for sync status.");
  if(status==="error")toast("Couldn’t save the entire video. Check the destination and retry.");
};
$("#driveChoose").onclick=async()=>{
  if(driveButton.disabled || !exportName)return;
  const name=exportName.replace(/^pc:/,""),pc=exportName.startsWith("pc:");
  driveDialog.close();
  driveButton.disabled=true;
  driveButton.querySelector("span").textContent="Saving…";
  driveButton.title="Saving recording";
  try{
    if(window.phone?.saveDrive){window.phone.saveDrive(name,pc);return}
    const result=await api("/api/drive/export",{name,pc});
    window.driveExportDone(result.cancelled?"cancelled":result.file?"saved":"error");
  }catch(e){
    window.driveExportDone("cancelled");
    toast(e.message || "Couldn’t save the recording.");
  }
};
$("#keepClip").onclick = async () => {
  const b = $("#keepClip"), name = chosen;
  b.disabled = true;
  try { await api(isCard(name) ? "/api/card/save" : "/api/cloud/save",{name}); toast("Saved to this device"); if (chosen===name) b.textContent = "Saved"; load(); }
  catch(e) { toast(e.message); if (chosen===name) b.disabled = false; }
};
player.onloadedmetadata = () => {
  if(pendingSeek?.name===chosen)player.currentTime=Math.min(player.duration,pendingSeek.offset);
  pendingSeek=null;
  seek.max = player.duration; seek.step = .01; seek.disabled = false; player.playbackRate = +$("#rate").value; progress(); };
player.ontimeupdate = ()=>{progress();cursor()};
player.onended = () => {
  if(!chosen)return;
  if($("#followTime").getAttribute("aria-pressed")==="true"){
    const list=timed.slice().sort((a,b)=>parts(a.name).day.localeCompare(parts(b.name).day)||atSecond(a.name)-atSecond(b.name));
    const i=list.findIndex(c=>clipKey(c)===chosen);
    if(i>=0 && list[i+1])return open(list[i+1]);
  }
  const next=isCard(chosen) && cardNext(chosen);if(next)open(next);
};
player.onplay = player.onpause = () => { button.textContent = player.paused ? "Play" : "Pause"; };
player.onerror = () => { if (player.getAttribute("src")) elapsed.textContent = chosen?.startsWith("drive:")?"Cannot play this backup. Check your Drive connection and refresh.":chosen?.startsWith("pc:")?"Cannot play this PC recording. Check PC Pair and sharing.":isCloud(chosen || "") || isCard(chosen || "") ? "This video can’t be played here. Press Download to watch it in your video player." : "This recording was made by the older CamViewer. Press Download to watch it in your video player."; };
button.onclick = () => player.paused ? player.play().catch(() => {}) : player.pause();
player.onclick = button.onclick;
$("#rate").onchange = () => { player.playbackRate = +$("#rate").value; };
seek.oninput = () => {
  resume ??= !player.paused;
  player.pause();
  player.currentTime = +seek.value;
  seek.style.setProperty("--progress",100*seek.value/(seek.max || 1)+"%");
  elapsed.textContent = clock(+seek.value)+" / "+clock(player.duration);
};
seek.onchange = () => { const go = resume; resume = undefined; if (go) player.play().catch(() => {}); };
route();
})();
