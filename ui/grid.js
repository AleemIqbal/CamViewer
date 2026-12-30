// All cameras on one page. They arrive together in one answer, because a browser opens only six at once.
(() => {
const box = $("#gridTiles"), note = $("#gridNote");
const layout = $("#gridLayout"), compact = matchMedia("(max-width:720px)");
const edit=$("#editGrid"),reset=$("#resetGrid");
let editing=false,preferences={};
try {preferences=JSON.parse(localStorage.getItem("tile-layouts")||"{}")}catch{}
const profile=()=>compact.matches?"phone":"wide";
const settings=()=>preferences[profile()]??={order:[],sizes:{},columns:"auto"};
const save=()=>localStorage.setItem("tile-layouts",JSON.stringify(preferences));
const keys=()=>[...box.children].map(n=>n.dataset.id);
function arrange(){
  const p=settings(), custom=editing || p.order.length || Object.keys(p.sizes).length;
  box.classList.toggle("custom",!!custom);
  const ids=keys(),cols=+layout.value || (compact.matches?2:Math.min(3,Math.max(1,ids.length)));
  if(custom){
    box.style.setProperty("--columns",cols);
    box.style.setProperty("--unit",Math.max(44,Math.round((box.clientWidth-8*(cols-1))/cols*9/16/2)-4)+"px");
  }
  const order=[...new Set([...p.order,...ids])];
  for(const n of box.children){
    const [x,y]=p.sizes[n.dataset.id]||[1,2];
    n.style.order=custom?order.indexOf(n.dataset.id):"";
    n.style.gridColumn=custom?"span "+Math.min(x,cols):"";
    n.style.gridRow=custom?"span "+y:"";
  }
}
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
  arrange();
}
layout.onchange=()=>{settings().columns=layout.value;save();applyLayout()};
function restoreLayout(){layout.value=settings().columns;applyLayout()}
compact.addEventListener("change",restoreLayout);
restoreLayout();
new ResizeObserver(arrange).observe(box);
edit.onclick=()=>{
  editing=!editing;reset.hidden=!editing;
  edit.setAttribute("aria-pressed",editing);
  edit.textContent=editing?"Done":"Edit layout";
  box.classList.toggle("editing",editing);$("#gridPage").classList.toggle("editing",editing);
  if(editing){note.hidden=false;note.dataset.previous=note.textContent;note.textContent="Drag to reorder. Drag the corner to resize. Arrow keys reorder, Shift + arrows resize."}
  else { note.textContent=note.dataset.previous||""; applyLayout(); }
  arrange();
};
reset.onclick=()=>{delete preferences[profile()];save();restoreLayout()};
function reorder(id,target){
  const p=settings(), order=[...new Set([...p.order,...keys()])].filter(k=>keys().includes(k));
  const at=order.indexOf(target);
  if(at<0 || !order.includes(id))return;
  order.splice(order.indexOf(id),1);order.splice(at,0,id);p.order=order;arrange();
}
function resize(id,w,h){
  settings().sizes[id]=[Math.max(1,Math.min(+box.style.getPropertyValue("--columns"),w)),Math.max(1,Math.min(8,h))];
  arrange();
}
function handles(n,id){
  n.dataset.id=id;
  const grip=make("span",{className:"sizeGrip",textContent:"⤡",title:"Resize tile"});
  n.append(grip);
  let drag;
  n.onpointerdown=e=>{
    if(!editing || e.button!==0)return;
    n.setPointerCapture(e.pointerId);n.classList.add("dragging");
    drag={resize:e.target===grip,at:n.getBoundingClientRect()};
  };
  n.onpointermove=e=>{
    if(!drag || !n.hasPointerCapture(e.pointerId))return;
    if(drag.resize){
      const unit=(box.clientWidth+8)/Number(box.style.getPropertyValue("--columns"));
      resize(id,Math.round((e.clientX-drag.at.left+8)/unit),Math.round((e.clientY-drag.at.top+8)/(parseFloat(box.style.getPropertyValue("--unit"))+8)));
    }else{
      drag.target?.classList.remove("destination");
      drag.target=document.elementFromPoint(e.clientX,e.clientY)?.closest(".gridTile");
      if(drag.target!==n)drag.target?.classList.add("destination");
    }
  };
  n.onlostpointercapture=()=>{
    if(drag?.target){drag.target.classList.remove("destination");reorder(id,drag.target.dataset.id)}
    n.classList.remove("dragging");drag=null;save();
  };
  n.onkeydown=e=>{
    if(!editing || !e.key.startsWith("Arrow"))return;
    e.preventDefault();e.stopPropagation();
    const dir=["ArrowLeft","ArrowUp"].includes(e.key)?-1:1;
    if(e.shiftKey){
      const [x,y]=settings().sizes[id]||[1,2];
      if(["ArrowLeft","ArrowRight"].includes(e.key))resize(id,x+dir,y);else resize(id,x,y+dir);
    }else{
      const order=[...box.children].sort((a,b)=>a.style.order-b.style.order).map(n=>n.dataset.id);
      reorder(id,order[order.indexOf(id)+dir]);
    }
    save();
  };
}
let turn = 0, control = null, tiles = [];
const make = (tag,props={},...children) => { const n = Object.assign(document.createElement(tag),props); n.append(...children); return n; };

function tile(camera) {
  const video = make("video",{muted:true,playsInline:true,autoplay:true}), status = make("small",{textContent:"Connecting…"});
  const node = make("button",{className:"gridTile"},video,make("span",{className:"tileText"},make("b",{textContent:camera.name}),status));
  node.setAttribute("aria-label","Open "+camera.name);
  handles(node,String(camera.id));
  node.onclick = () => {if(!editing)openCamera(camera,node)};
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

window.openCameraFromHealth = openCamera;
function show({cameras:list,twice}) {
  tiles.forEach(t => t.drop());
  tiles = list.map(tile);
  box.replaceChildren(...tiles.map(t => t.node));
  box.dataset.count = Math.min(list.length,5);
  arrange();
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
