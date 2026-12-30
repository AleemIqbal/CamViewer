// AI controls, notifications and instant replay. All coordinates refer to the camera image.
(() => {
const pane=$("#aiPane");
const make=(tag,props={},...children)=>{const e=Object.assign(document.createElement(tag),props);e.append(...children);return e};
const note=text=>make("p",{className:"note",textContent:text});
const heading=text=>make("h3",{textContent:text});
function row(title,hint,control) {
  control.setAttribute("aria-label",title);
  const label=make("span",{className:"rowText"},make("b",{textContent:title}));
  if(hint) label.append(make("small",{textContent:hint}));
  return make("label",{className:"setRow"},label,control);
}
function toggle(title,hint,value,apply) {
  const e=make("input",{type:"checkbox",checked:value,className:"switch"});
  e.setAttribute("role","switch");
  e.onchange=async()=>{
    const on=e.checked;
    e.disabled=true;
    try {await apply(on)}
    catch(err){e.checked=!on; toast(err.message)}
    finally{e.disabled=false}
  };
  return row(title,hint,e);
}
const save=body=>api("/api/analytics",body);
let pending;
window.monitorReply=on=>{pending?.(on);pending=null};
async function alerts(on) {
  if(window.phone?.monitor){
    const result=await new Promise(resolve=>{pending=resolve;window.phone.monitor(on)});
    if(result!==on) throw Error("Allow notifications to start monitoring.");
  }
  try {await save({notifications:on})}
  catch(e){if(on)window.phone?.monitor?.(false);throw e}
}
function notificationRow(s){
  return toggle("Background alerts",window.phone?.monitor?
    "Receive alerts for enabled recordings. Keeps cameras connected until stopped and uses battery and data.":mac ? "Show Mac notifications for enabled recording rules while CamViewer runs. Allow them when macOS asks, or later in System Settings, Notifications." : "Show Windows alerts for enabled recording rules while CamViewer runs.",
    window.phone?.monitoring?.() ?? s.notifications,alerts);
}
window.cameraExtras=audioOnly=>{
  const box=make("div",{},note("Reading preferences…"));
  api("/api/analytics").then(s=>{
    box.replaceChildren(toggle("Record camera audio",s.has_audio===false?"No supported audio. Check Settings → Sound.":"Include the camera microphone in manual and motion clips.",s.audio,on=>save({audio:on})));
    if(!audioOnly){
      box.prepend(heading("Recordings and alerts"));
      if(s.desktop)box.append(toggle("Share PC recordings","All paired devices can view and download this "+(mac ? "Mac" : "PC")+"’s local clips.",s.sharing,on=>save({sharing:on})));
      if(s.desktop || window.phone?.monitor)box.append(notificationRow(s));
    }
  },e=>box.replaceChildren(note(e.message)));
  return box;
};
let lastId="",request=0;
function parkingStatus(text){
  const label=$("#parkingStatus");
  if(!label)return;
  label.textContent=text;
  label.classList.toggle("armed",text.startsWith("Armed"));
}
function parkingEditor(initial,saveZone){
  const canvas=make("canvas",{id:"zoneEditor",width:640,height:360,tabIndex:0});
  canvas.setAttribute("aria-label","Parking zone. Use arrows to move or Shift and arrows to resize.");
  const ctx=canvas.getContext("2d"),clamp=(x,a=0,b=1)=>Math.max(a,Math.min(b,x));
  let zone=initial.slice(),start=null,saved=zone.slice(),busy=false;
  function paint(){
    const w=canvas.width,h=canvas.height;
    ctx.fillStyle="#10171d";ctx.fillRect(0,0,w,h);
    if(img.readyState>=2 && !window.replaying)ctx.drawImage(img,0,0,w,h);
    else {
      ctx.fillStyle="#fff";ctx.font="26px sans-serif";ctx.textAlign="center";
      ctx.fillText("Return to live video to set the zone",w/2,h/2);
    }
    const [l,t,r,b]=zone.map((n,i)=>n*(i%2?h:w));
    ctx.fillStyle="#060c1288";ctx.beginPath();ctx.rect(0,0,w,h);ctx.rect(l,t,r-l,b-t);ctx.fill("evenodd");
    ctx.strokeStyle="#ffba59";ctx.lineWidth=4;ctx.strokeRect(l,t,r-l,b-t);
    ctx.fillStyle="#ffba59";
    for(const x of [l,r])for(const y of [t,b]){ctx.beginPath();ctx.arc(x,y,9,0,Math.PI*2);ctx.fill()}
  }
  const point=e=>{
    const rect=canvas.getBoundingClientRect();
    return [clamp((e.clientX-rect.left)/rect.width),clamp((e.clientY-rect.top)/rect.height)];
  };
  function move(dx,dy){
    const [l,t,r,b]=saved;
    dx=clamp(dx,-l,1-r);dy=clamp(dy,-t,1-b);
    zone=[l+dx,t+dy,r+dx,b+dy];paint();
  }
  async function commit(){
    busy=true;
    try{await saveZone(zone.slice());saved=zone.slice();parkingStatus("Checking new zone…")}
    catch(e){zone=saved.slice();paint();toast(e.message)}
    finally{busy=false}
  }
  canvas.onpointerdown=e=>{
    if(start||busy||window.replaying||!hasFrame)return;
    const [x,y]=point(e),[l,t,r,b]=saved;
    const a=Math.abs(x-l)<Math.abs(x-r)?0:2,c=Math.abs(y-t)<Math.abs(y-b)?1:3;
    const corner=Math.abs(x-saved[a])<.065 && Math.abs(y-saved[c])<.1;
    start={x,y,a,c,corner,inside:x>=l&&x<=r&&y>=t&&y<=b};
    canvas.setPointerCapture(e.pointerId);
  };
  canvas.onpointermove=e=>{
    if(!start||!canvas.hasPointerCapture(e.pointerId))return;
    const [x,y]=point(e),{a,c}=start;
    if(start.corner){
      zone[a]=a===0?Math.min(x,saved[2]-.08):Math.max(x,saved[0]+.08);
      zone[c]=c===1?Math.min(y,saved[3]-.08):Math.max(y,saved[1]+.08);
    }else if(start.inside)return move(x-start.x,y-start.y);
    else zone=[Math.min(start.x,x),Math.min(start.y,y),Math.max(start.x,x),Math.max(start.y,y)];
    paint();
  };
  canvas.onpointercancel=()=>{start=null;zone=saved.slice();paint()};
  canvas.onpointerup=e=>{
    if(!start||!canvas.hasPointerCapture(e.pointerId))return;
    start=null;
    if(zone[2]-zone[0]<.075||zone[3]-zone[1]<.075){canvas.onpointercancel();return toast("Draw a larger parking zone.")}
    commit();
  };
  canvas.onkeydown=e=>{
    const delta={ArrowLeft:[-.03,0],ArrowRight:[.03,0],ArrowUp:[0,-.03],ArrowDown:[0,.03]}[e.key];
    if(!delta)return;
    e.preventDefault();e.stopPropagation();
    if(busy||start||window.replaying||!hasFrame)return;
    if(e.shiftKey){zone[2]=clamp(zone[2]+delta[0],zone[0]+.08);zone[3]=clamp(zone[3]+delta[1],zone[1]+.08);paint()}
    else move(...delta);
    commit();
  };
  const redraw=()=>{if(canvas.isConnected&&!pane.hidden){if(!document.hidden && document.body.dataset.page==="live")paint();setTimeout(redraw,850)}};
  requestAnimationFrame(redraw);
  return canvas;
}
async function refreshPane(){
  const turn=++request;
  try {
    const s=await api("/api/analytics");
    if(turn!==request || pane.hidden)return;
    lastId=s.id;
    build(s);
  }catch(e){if(turn===request)pane.replaceChildren(note(e.message))}
}
function build(s){
  let o=s.options;
  const controls=make("div");
  async function change(key,value,rebuild=true,capture=false){
    const next={...o,[key]:value};
    if(!next.parking || key==="zone")next.parked_view=[];
    controls.inert=true;
    try{
      const result=await save({id:s.id,options:next,capture});
      s.options=o=result.options||next;
      if(["parking","parked_view","zone","missing"].includes(key))s.parking="Checking parking space…";
      if(rebuild && lastId===s.id)build(s);
      refresh();
    }finally{controls.inert=false}
  }
  const option=(key,title,detail)=>toggle(title,detail,o[key],on=>change(key,on));
  function seconds(key,min,max){
    const e=make("input",{type:"number",min,max,step:1,value:o[key]});
    e.onchange=async()=>{
      if(!e.value || !e.checkValidity()){e.value=o[key];return toast("Choose "+min+" to "+max+" seconds.")}
      try{await change(key,+e.value,false)}catch(err){e.value=o[key];toast(err.message)}
    };
    return row(key==="missing"?"Missing for (seconds)":"Wait (seconds)","",e);
  }
  controls.append(heading("Live view"),option("labels","Person & animal labels","Show names above detected people and moving animals. Live video only."),
    personSwitch(),option("zoom","AI auto-zoom","Follow a person without moving the camera."),
    option("heat","Activity heatmap","Show where people move during this viewing session."));
  if(o.heat)controls.append(make("div",{className:"heatScale"},"Less",make("i"),"More"),
    make("p",{id:"heatStatus",className:"note",textContent:"Checking activity…"}),
    make("button",{textContent:"Clear heatmap",onclick:()=>save({reset:true}).then(heat,e=>toast(e.message))}));
  controls.append(heading("Parking protection"),option("parking","Motorcycle & car theft detection","Save a protected clip if a parked vehicle moves away. Use a fixed camera."));
  if(o.parking){
    const manual=!!o.parked_view?.length;
    const reference=make("button",{textContent:manual?"Use vehicle detection":"Save parked view",onclick:async()=>{
      if(!manual && (!hasFrame || window.replaying))return toast("Return to live video first.");
      try{await change("parked_view",[],true,!manual)}
      catch(err){toast(err.message)}
    }});
    controls.append(make("output",{id:"parkingStatus",textContent:s.parking}),
      parkingEditor(o.zone,zone=>change("zone",zone,manual)),
      note("Drag the box and its corners around one parking space. Wait for Armed. A blocked view or poor lighting can cause a false alert."),
      reference,
      note(manual?"Watching for changes to your saved view. Moving the box or turning this rule off clears the reference.":"For a covered vehicle, save the occupied view to watch for changes instead of recognizing a car or motorcycle."),
      seconds("missing",3,20),
      note("See Events → Possible theft. Turn on Background alerts for notifications. No automatic siren."));
    if(s.canMonitor && !o.monitor)controls.append(note("Enable Monitor this camera below to keep watching after switching cameras."));
  }
  controls.append(heading("Record events"),motionSwitch(),note("Each enabled rule also saves its own clips, even when general motion recording is off."),
    option("tripwire","Virtual tripwire","Detect people crossing a line."));
  if(o.tripwire){
    const canvas=make("canvas",{id:"wireEditor",width:512,height:288});
    const ctx=canvas.getContext("2d");
    let line=o.line.slice(),drag=-1;
    function paint(){
      if(!canvas.isConnected || pane.hidden)return;
      const w=canvas.width,h=canvas.height;
      ctx.fillStyle="#10171d";ctx.fillRect(0,0,w,h);
      if(img.readyState>=2)ctx.drawImage(img,0,0,w,h);
      const [x,y,u,v]=line.map((n,i)=>n*(i%2?h:w));
      ctx.strokeStyle="#ffbc54";ctx.lineWidth=5;ctx.beginPath();ctx.moveTo(x,y);ctx.lineTo(u,v);ctx.stroke();
      for(const [a,b] of [[x,y],[u,v]]){ctx.fillStyle="white";ctx.beginPath();ctx.arc(a,b,10,0,Math.PI*2);ctx.fill()}
      const d=Math.hypot(u-x,v-y)||1;
      ctx.font="bold 34px sans-serif";ctx.textAlign="center";ctx.textBaseline="middle";
      for(const sign of [-1,1]){
        const a=(x+u)/2-sign*(v-y)*30/d,b=(y+v)/2+sign*(u-x)*30/d;
        const text=sign>0?"+":"−";ctx.strokeStyle="#111";ctx.strokeText(text,a,b);ctx.fillText(text,a,b);
      }
    }
    function move(e){
      const b=canvas.getBoundingClientRect(),clamp=n=>Math.max(0,Math.min(n,1));
      const x=clamp((e.clientX-b.left)/b.width),y=clamp((e.clientY-b.top)/b.height);
      if(drag<0) drag=Math.hypot(line[0]-x,line[1]-y)<Math.hypot(line[2]-x,line[3]-y)?0:2;
      line[drag]=x;line[drag+1]=y;paint();
    }
    canvas.onpointerdown=e=>{canvas.setPointerCapture(e.pointerId);move(e)};
    canvas.onpointermove=e=>{if(canvas.hasPointerCapture(e.pointerId))move(e)};
    canvas.onpointerup=async()=>{drag=-1;try{await change("line",line.slice(),false)}catch(e){line=o.line.slice();paint();toast(e.message)}};
    canvas.onpointercancel=()=>{drag=-1;line=o.line.slice();paint()};
    const select=make("select",{},new Option("Both ways","0"),new Option("Toward +","1"),new Option("Toward −","-1"));
    select.value=o.direction;
    select.onchange=()=>change("direction",+select.value,false).catch(e=>{select.value=o.direction;toast(e.message)});
    controls.append(canvas,note("Drag either endpoint on the unzoomed image."),row("Direction","",select));
    const redraw=()=>{if(canvas.isConnected && !pane.hidden){paint();setTimeout(redraw,900)}};
    requestAnimationFrame(redraw);
  }
  controls.append(option("loiter","Loitering","A person stays in view."));
  if(o.loiter) controls.append(seconds("dwell",3,55));
  controls.append(option("abandoned","Possible abandoned object","A stable change remains after someone leaves. Use a fixed view."));
  if(o.abandoned)controls.append(seconds("unattended",10,300));
  controls.append(option("vehicles","Vehicles","Moving cars, bikes and other transport."),option("animals","Animals","Moving pets, birds and other animals."),heading("Monitoring"));
  if(s.canMonitor) controls.append(option("monitor","Monitor this camera","Record people even when you switch views. Enable on each saved camera. Uses more CPU."));
  else controls.append(note("Use Local Network or PC Pair for multi-camera monitoring."));
  if(s.desktop || window.phone?.monitor)controls.append(notificationRow(s));
  const list=make("div",{id:"monitorList"});
  for(const m of s.monitors)list.append(note(m.camera+" · "+(m.error || (m.saving?"Recording":m.state))));
  controls.append(list);
  pane.replaceChildren(controls);
  if(o.parking)parkingStatus(s.parking);
  if(o.heat)heat();
}
setInterval(async()=>{
  const list=$("#monitorList");
  if(!list || pane.hidden || document.hidden || document.body.dataset.page!=="live")return;
  try{
    const s=await api("/api/analytics");
    if(lastId!==s.id || !list.isConnected)return;
    parkingStatus(s.parking);
    list.replaceChildren(...s.monitors.map(m=>note(m.camera+" · "+(m.error || (m.saving?"Recording":m.state)))));
  }catch{}
},2500);
new MutationObserver(()=>{if(!pane.hidden)refreshPane()}).observe(pane,{attributes:true,attributeFilter:["hidden"]});
document.addEventListener("motion",()=>{if(!pane.hidden && current?.id!==lastId)refreshPane()});

const overlay=$("#thermal");
async function heat(){
  overlay.hidden=!motion.heat || !hasFrame || window.replaying || document.body.dataset.page!=="live";
  const status=$("#heatStatus");
  if(status && overlay.hidden)status.textContent="Return to live video to see the heatmap.";
  if(overlay.hidden || document.hidden)return;
  const {cells}=await api("/api/heat").catch(()=>({cells:[]}));
  if(status)status.textContent=!cells.length?"Heatmap unavailable.":cells.some(Boolean)?"Warmer colors show more foot traffic. Switching cameras clears the map.":"Waiting for a person to move through the picture.";
  const peak=Math.max(1,...cells);
  const w=overlay.width,h=overlay.height=Math.max(1,Math.round(w*img.videoHeight/(img.videoWidth||1)));
  const ctx=overlay.getContext("2d");
  cells.forEach((hits,i)=>{
    if(!hits)return;
    const x=(i%32+.5)*w/32,y=(Math.floor(i/32)+.5)*h/18,r=w*.06;
    const g=ctx.createRadialGradient(x,y,0,x,y,r),n=Math.sqrt(hits/peak);
    g.addColorStop(0,"hsla("+Math.round(165*(1-n))+",100%,55%,.66)");
    g.addColorStop(1,"rgba(255,165,40,0)");
    ctx.fillStyle=g;ctx.fillRect(x-r,y-r,2*r,2*r);
  });
}
setInterval(heat,1600);
const slider=$("#scrubLive"),bar=$("#rewindBar"),rewind=$("#rewind");
const edge=()=>img.buffered.length?img.buffered.end(img.buffered.length-1):0;
const start=()=>img.buffered.length?img.buffered.start(img.buffered.length-1):0;
function mode(on){
  window.replaying=on;
  bar.hidden=!on;rewind.setAttribute("aria-pressed",on);
  document.dispatchEvent(new Event("replay"));
  heat();
}
const goLive=window.endReplay=()=>{
  if(window.replaying && edge())img.currentTime=Math.max(start(),edge()-.15);
  mode(false);
};
rewind.onclick=()=>{
  if(window.replaying)return goLive();
  if(edge()-start()<1)return toast("Waiting for more live video…");
  mode(true);img.playbackRate=1;img.currentTime=Math.max(start(),edge()-15);
};
$("#goLive").onclick=goLive;
slider.oninput=()=>{img.currentTime=Math.max(start(),edge()-Number(slider.max)+Number(slider.value))};
setInterval(()=>{
  const available=Math.min(60,edge()-start());
  rewind.disabled=!hasFrame || available<1;
  if(!window.replaying)return;
  if(!hasFrame || !available)return goLive();
  const delay=Math.max(0,edge()-img.currentTime);
  slider.max=available;
  slider.value=Math.max(0,available-delay);
  $("#behind").textContent="−"+Math.round(delay)+"s";
},300);
document.addEventListener("page",goLive);
})();
