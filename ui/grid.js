// All cameras on one page. They arrive together in one answer, because a browser opens only six at once.
(() => {
const box = $("#gridTiles"), note = $("#gridNote");
const layout = $("#gridLayout"), compact = matchMedia("(max-width:720px)");
function applyLayout() {
  for (const option of layout.options) option.hidden = compact.matches && Number(option.value)>2;
  if (compact.matches && Number(layout.value)>2) layout.value = "2";
  if (layout.value==="auto") {
    delete box.dataset.layout;
    box.style.removeProperty("--columns");
  } else {
    box.dataset.layout = layout.value;
    box.style.setProperty("--columns",layout.value);
  }
}
layout.onchange = applyLayout;
compact.addEventListener("change",applyLayout);
applyLayout();
let turn = 0, control = null, tiles = [];
const make = (tag,props={},...children) => { const n = Object.assign(document.createElement(tag),props); n.append(...children); return n; };

function tile(camera) {
  const video = make("video",{muted:true,playsInline:true,autoplay:true}), status = make("small",{textContent:"Connecting…"});
  const node = make("button",{className:"gridTile"},video,make("span",{className:"tileText"},make("b",{textContent:camera.name}),status));
  node.setAttribute("aria-label","Open "+camera.name);
  node.onclick = () => openCamera(camera,node);
  let source = null, buffer = null, waiting = [], address = "";
  const say = text => { status.textContent = text; };
  const how = camera.v380 ? "Live · V380" : "Live";
  function drop() {
    source = buffer = null;
    waiting = [];
    node.classList.remove("on");
    if (address) { URL.revokeObjectURL(address); address = ""; video.removeAttribute("src"); video.load(); }
  }
  function pump() {
    if (!buffer || buffer.updating) return;
    try {
      const ranges = buffer.buffered;
      if (ranges.length) {
        const end = ranges.end(ranges.length-1), behind = end-video.currentTime;
        if (behind>2 || behind<0) video.currentTime = Math.max(0,end-.2);
        video.playbackRate = behind>.6 ? 1.08 : 1;
        if (video.paused) video.play().catch(() => {});
        if (video.currentTime-12>ranges.start(0)+10) return buffer.remove(0,video.currentTime-12);
      }
      if (waiting.length) buffer.appendBuffer(waiting.shift());
    } catch { drop(); say("Video error"); }
  }
  video.onplaying = video.onloadeddata = () => { node.classList.add("on"); say(how); };
  return {node,drop,
    status(text) {
      if (text==="Live" || text==="Waiting for video" && source) return;
      if (source) drop();
      say(text.replace("Cannot open video stream - ","").replace("...","…"));
    },
    format(codec) {
      drop();
      const type = 'video/mp4; codecs="'+codec+'"';
      if (!window.MediaSource?.isTypeSupported(type)) return say(type.includes("hvc1") ? "This device cannot play H.265 video" : "This device cannot play this camera’s video");
      const mine = source = new MediaSource();
      address = video.src = URL.createObjectURL(source);
      source.addEventListener("sourceopen",() => {
        if (mine!==source) return;
        buffer = source.addSourceBuffer(type);
        buffer.addEventListener("updateend",pump);
        pump();
      },{once:true});
    },
    video(data) {
      if (!source) return;
      waiting.push(data);
      if (waiting.length>200) { drop(); return say("Too slow for this device"); }
      pump();
    }};
}

async function openCamera(camera,node) {
  if (!camera.active && recording && !confirm("Switching cameras stops the recording. Continue?")) return;
  node.disabled = true;
  try {
    if (camera.active) return location.hash = "#live";
    const status = await api("/api/status");
    if (camera.v380 && status.server!=="v380") await api("/api/server",{to:"v380"});
    await api("/api/cameras/select",{id:camera.v380 ? +camera.id.slice(5) : camera.id});
    current = null;
    location.hash = "#live";
    reconnect(); refresh();
  } catch(e) { toast(e.message); }
  finally { node.disabled = false; }
}

function show({cameras:list,twice}) {
  tiles.forEach(t => t.drop());
  tiles = list.map(tile);
  box.replaceChildren(...tiles.map(t => t.node));
  box.dataset.count = Math.min(list.length,5);
  note.textContent = list.length ? list.length===1 ? "Add another camera to see them side by side." : "" : "No cameras yet. Add your first one.";
  if (twice) note.append("Is one of these cameras showing twice? Choose it under “Same camera on V380”. ",
    make("button",{textContent:"Open V380 Servers",onclick:() => window.setUpServer("v380",false)}));
}
async function watch() {
  const mine = ++turn, decoder = new TextDecoder();
  control?.abort();
  control = new AbortController();
  const signal = control.signal;
  try {
    const response = await fetch("/api/grid",{signal});
    if (!response.ok) throw Error();
    const reader = response.body.getReader();
    // Parts can arrive cut anywhere: collect until one is whole.
    let have = new Uint8Array(0);
    while (mine===turn) {
      const {value,done} = await reader.read();
      if (done || mine!==turn) break;
      const all = new Uint8Array(have.length+value.length);
      all.set(have); all.set(value,have.length);
      let at = 0;
      while (all.length-at>=6) {
        const size = new DataView(all.buffer).getUint32(at+2);
        if (all.length-at-6<size) break;
        const camera = tiles[all[at]], kind = all[at+1], data = all.slice(at+6,at+6+size);
        at += 6+size;
        if (kind===0) show(JSON.parse(decoder.decode(data)));
        else if (kind===1) camera?.status(decoder.decode(data));
        else if (kind===2) camera?.format(decoder.decode(data));
        else if (kind===3) camera?.video(data);
      }
      have = all.slice(at);
    }
  } catch {}
  if (mine!==turn) return;
  // It ends when the cameras change. Ask again, but not in a rush when CamViewer itself is gone or there are none.
  setTimeout(() => { if (mine===turn) watch(); },tiles.length ? 1000 : 4000);
}
function stop() { turn++; control?.abort(); tiles.forEach(t => t.drop()); }
let on = false;
function follow() {
  const want = document.body.dataset.page==="grid" && !document.hidden;
  if (want===on) return;
  on = want;
  if (on) watch(); else stop();
}
document.addEventListener("page",follow);
document.addEventListener("v380",() => { if (on) watch(); });
document.addEventListener("visibilitychange",follow);
$("#gridAdd").onclick = () => openSettings(true);
follow();
})();
