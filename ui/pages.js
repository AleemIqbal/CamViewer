// Playback and Events pages, the clip player, and the Recents strip on the live page.
(() => {
const make = (tag, props={}, ...children) => {
  const node = Object.assign(document.createElement(tag),props);
  node.append(...children);
  return node;
};
const isCloud = name => /^cloud_/.test(name);
const parts = name => {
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
    () => saveMotion(true).then(() => toast("Motion clips on"),e => toast(e.message))),...cards);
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
  $("#clipFilter").hidden = $("#deviceDays").hidden = source==="cloud";
  $("#cloudPick").hidden = source!=="cloud";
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
document.addEventListener("motion",() => { $("#eventsSwitch input").checked = motion.on; });
function drawEvents() {
  if (page!=="events") return;
  const list = clips.filter(c => c.motion), stop = blocked();
  $("#eventList").replaceChildren(...(stop || (list.length ? byDay(list,card,"clipGrid") : [make("p",{className:"note",
    textContent:motion.on ? "No clips yet. Movement in the picture will appear here." : "Turn on motion clips to record movement automatically."})])));
  const alerts = window.motionHistory;
  $("#tabAlerts").hidden = !alerts.length;
  $("#alertList").replaceChildren(...alerts.map(a => make("figure",{},make("img",{src:a.image,alt:"Motion preview"}),
    make("figcaption",{textContent:a.time+" · "+a.area+"% changed"}))));
}
function motionSwitch() {
  const row = make("div",{className:"setRow"});
  row.innerHTML = '<span class="rowText"><b>Save motion clips</b><small>Saved on this device only. The oldest are deleted after 5 GB.</small></span><input type="checkbox" class="switch" role="switch" aria-label="Save motion clips">';
  const input = row.lastChild;
  input.checked = motion.on;
  input.onchange = () => saveMotion(input.checked).catch(e => { input.checked = !input.checked; toast(e.message); });
  return row;
}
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
  $("#playerTitle").textContent = /^(rec|motion|cloud)_/.test(name) ? clipTitle({name}) : "Recording";
  $("#downloadClip").href = "/api/download"+query;
  elapsed.textContent = "";
  seek.value = 0;
  seek.disabled = true;
  resume = undefined;
  for (const b of document.querySelectorAll(".clipRow")) b.dataset.name===name ? b.setAttribute("aria-current","true") : b.removeAttribute("aria-current");
  $("#keepClip").hidden = !isCloud(name);
  $("#keepClip").disabled = false;
  $("#keepClip").textContent = "Save to this device";
  if (!isCloud(name)) {
    player.src = "/api/clip"+query;
    return player.play().catch(() => {});
  }
  // V380's servers are slow: say so, instead of a player that seems stuck.
  player.pause();
  player.removeAttribute("src");
  player.load();
  elapsed.textContent = "Getting the video from V380…";
  api("/api/cloud/fetch",{name}).then(() => {
    if (chosen!==name) return;
    player.src = "/api/clip"+query;
    player.play().catch(() => {});
  },e => { if (chosen===name) elapsed.textContent = e.message; });
}
$("#keepClip").onclick = async () => {
  const b = $("#keepClip"), name = chosen;
  b.disabled = true;
  try { await api("/api/cloud/save",{name}); toast("Saved to this device"); if (chosen===name) b.textContent = "Saved"; load(); }
  catch(e) { toast(e.message); if (chosen===name) b.disabled = false; }
};
player.onloadedmetadata = () => { seek.max = player.duration; seek.step = .01; seek.disabled = false; player.playbackRate = +$("#rate").value; progress(); };
player.ontimeupdate = progress;
player.onplay = player.onpause = () => { button.textContent = player.paused ? "Play" : "Pause"; };
player.onerror = () => { if (player.getAttribute("src")) elapsed.textContent = isCloud(chosen || "") ? "This video can’t be played here. Press Download to watch it in your video player." : "This recording was made by the older CamViewer. Press Download to watch it in your video player."; };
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
