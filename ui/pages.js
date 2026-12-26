// Playback and Events pages, the clip player, and the Recents strip on the live page.
(() => {
const make = (tag, props={}, ...children) => {
  const node = Object.assign(document.createElement(tag),props);
  node.append(...children);
  return node;
};
const isCloud = name => /^cloud_/.test(name), isCard = name => /^card_/.test(name);
const parts = name => {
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
const PAGES = ["live","grid","playback","events"];
let lastPage = "live";
let page = "live", clips = [], failure = "", chosen = null;
function route() {
  const [name,clip] = location.hash.slice(1).split("/");
  const next = PAGES.includes(name) ? name : "live";
  const moved = next!==page;
  page = next;
  document.body.dataset.page = page;
  for (const p of ["grid","playback","events"]) $("#"+p+"Page").hidden = p!==page;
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
    if (wanted && isCloud(wanted)) source = "cloud";
    if (wanted && isCard(wanted)) source = "card";
  } else { chosen = null; idle(); }
  if (page==="playback" || page==="events") load(); else drawRecents();
}
const open = clip => { location.hash = "#playback/"+encodeURIComponent(clip.name); };
window.addEventListener("hashchange",route);

// ---------- clips ----------
let asked = 0;
async function load() {
  const mine = ++asked;
  try {
    const response = await fetch("/api/clips"), data = await response.json();
    if (mine!==asked) return;
    failure = response.ok ? "" : data.error || "Recordings are unavailable.";
    clips = data.clips || [];
  } catch {
    if (mine!==asked) return;
    failure = "Recordings are unavailable. Is CamViewer still running?";
  }
  draw();
}
function draw() { drawRecents(); drawPlayback(); drawEvents(); }
function picture(clip) {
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
  b.title = kind(clip)+" · "+clipTitle(clip)+(clip.camera ? " · "+clip.camera : "");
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
  if (!motion.on && !clips.some(c => c.motion)) return box.replaceChildren(...message("Save a clip on this device whenever something moves.","Turn on",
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
for (const b of document.querySelectorAll("#clipSource button")) b.onclick = () => { source = b.value; drawPlayback(); };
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
  const row = clip => {
    const b = make("button",{className:"clipRow"},make("span",{},make("b",{textContent:parts(clip.name).clock}),
      make("small",{textContent:clock(clip.seconds)+" · "+clip.kind})));
    b.dataset.name = clip.name;
    if (clip.name===chosen) b.setAttribute("aria-current","true");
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
  const box = $("#clipList"), some = $("#cloudDay").options.length>0;
  $("#cloudDay").hidden = $("#cloudHour").hidden = !some || cloud.sign;
  $("#cloudCamera").hidden = $("#cloudAgain").hidden = cloud.sign || !$("#cloudCamera").options.length;
  if (cloud.busy) return box.replaceChildren(make("p",{className:"note",textContent:"Getting the list from V380…"}));
  if (cloud.error) return box.replaceChildren(make("p",{className:"note",textContent:cloud.error}),
    cloud.sign ? make("button",{className:"btn",textContent:"Sign in to V380",onclick:() => window.setUpServer("v380",false)}) : make("button",{textContent:"Try again",onclick:() => openCloud()}));
  const hour = $("#cloudHour").value, list = cloud.clips.filter(c => !hour || parts(c.name).clock.startsWith(hour));
  if (!list.length) return box.replaceChildren(make("p",{className:"note",textContent:"V380 has no cloud videos for this camera."}));
  const row = clip => {
    const small = make("img",{alt:"",loading:"lazy",src:"/api/cloud/thumb?name="+encodeURIComponent(clip.name)});
    small.onerror = () => small.remove();
    const b = make("button",{className:"clipRow"},make("span",{className:"clip"},small),make("span",{},make("b",{textContent:parts(clip.name).clock}),
      make("small",{textContent:[clip.seconds ? clock(clip.seconds) : "",clip.size ? megabytes(clip) : ""].filter(Boolean).join(" · ")})));
    b.dataset.name = clip.name;
    if (clip.name===chosen) b.setAttribute("aria-current","true");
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
  $("#clipFilter").hidden = $("#deviceDays").hidden = source!=="device";
  $("#cardPick").hidden = source!=="card";
  $("#cloudPick").hidden = source!=="cloud";
  if (source!=="card") drawnCard = null;
  else return sd.camera!==(current?.id ?? "") ? openCard() : (drawnCard!==sd.clips || !$("#clipList").firstChild) && drawCard();
  if (source==="cloud") return cloud.ready ? drawCloudOnce() : openCloud();
  drawnCloud = null;
  const day = $("#clipDay").value, box = $("#clipList"), stop = blocked();
  $("#clearDay").hidden = !day;
  for (const b of document.querySelectorAll("#clipFilter button")) b.setAttribute("aria-pressed",b.value===filter);
  if (stop) return box.replaceChildren(...stop);
  const list = clips.filter(c => (filter==="all" || c.motion===(filter==="motion")) && (!day || parts(c.name).day===day));
  if (!list.length) return box.replaceChildren(make("p",{className:"note",
    textContent:clips.length ? "Nothing matches these filters." : "No recordings yet. Press Record on the Live page to make one."}));
  const at = box.scrollTop;
  box.replaceChildren(...byDay(list,clip => {
    const b = make("button",{className:"clipRow"},make("span",{className:"clip"},picture(clip)),
      make("span",{},make("b",{textContent:parts(clip.name).clock}),make("small",{textContent:[kind(clip),clip.camera,megabytes(clip)].filter(Boolean).join(" · ")})));
    b.dataset.name = clip.name;
    if (clip.name===chosen) b.setAttribute("aria-current","true");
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
  const list = clips.filter(c => c.motion), stop = blocked();
  $("#eventList").replaceChildren(...(stop || (list.length ? byDay(list,card,"clipGrid") : [make("p",{className:"note",
    textContent:motion.on ? motion.people ? "No clips yet. People in the picture will appear here." : "No clips yet. Movement in the picture will appear here." : "Turn on motion clips to record movement automatically."})])));
  const alerts = window.motionHistory;
  $("#tabAlerts").hidden = !alerts.length;
  $("#alertList").replaceChildren(...alerts.map(a => make("figure",{},make("img",{src:a.image,alt:"Motion preview"}),
    make("figcaption",{textContent:a.time+" · "+a.area+"% changed"}))));
}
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
  const query = "?name="+encodeURIComponent(name);
  $("#playerBox").dataset.state = "open";
  $("#playerTitle").textContent = /^(rec|motion|cloud|card)_/.test(name) ? clipTitle({name}) : "Recording";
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
$("#keepClip").onclick = async () => {
  const b = $("#keepClip"), name = chosen;
  b.disabled = true;
  try { await api(isCard(name) ? "/api/card/save" : "/api/cloud/save",{name}); toast("Saved to this device"); if (chosen===name) b.textContent = "Saved"; load(); }
  catch(e) { toast(e.message); if (chosen===name) b.disabled = false; }
};
player.onloadedmetadata = () => { seek.max = player.duration; seek.step = .01; seek.disabled = false; player.playbackRate = +$("#rate").value; progress(); };
player.ontimeupdate = progress;
player.onended = () => { const next = chosen && isCard(chosen) && cardNext(chosen); if (next) open(next); };
player.onplay = player.onpause = () => { button.textContent = player.paused ? "Play" : "Pause"; };
player.onerror = () => { if (player.getAttribute("src")) elapsed.textContent = isCloud(chosen || "") || isCard(chosen || "") ? "This video can’t be played here. Press Download to watch it in your video player." : "This recording was made by the older CamViewer. Press Download to watch it in your video player."; };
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
