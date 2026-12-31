// Camera health uses the engine's existing streams. No camera polling from the page.
(() => {
const page=$("#healthPage"), rows=$("#healthRows"), filter=$("#healthFilter"), refresh=$("#healthRefresh");
const canvas=$("#healthChart canvas"), empty=$("#healthChart small");
const active=()=>!page.hidden && !document.hidden;
const el=(tag,text="",className="")=>Object.assign(document.createElement(tag),{textContent:text,className});
const metric=(id,value,unit="")=>{
  const node=$("#health"+id);
  node.replaceChildren(String(value));
  if(unit)node.append(el("span"," "+unit));
};
const size=bytes=>bytes>=1e12?[(bytes/1e12).toFixed(2),"TB"]:bytes>=1e9?[(bytes/1e9).toFixed(1),"GB"]:[Math.round(bytes/1e6),"MB"];
const speed=n=>n>=1e6?[(n/1e6).toFixed(2),"Mbps"]:[Math.round(n/1000),"kbps"];
const duration=s=>s==null?"—":s<60?s+"s":s<3600?Math.floor(s/60)+"m "+s%60+"s":
  s<86400?Math.floor(s/3600)+"h "+Math.floor(s%3600/60)+"m":Math.floor(s/86400)+"d "+Math.floor(s%86400/3600)+"h";
const online=c=>c.stream?.state==="Live";
const problem=c=>c.stream && (c.stream.issues?.length || c.stream.error || ["Stalled","Offline"].includes(c.stream.state));
const writing=c=>c.stream?.saving || c.stream?.recording;
function rate(c){
  const data=c.stream?.bits.slice(-5).filter(v=>v!=null) || [];
  return data.length && online(c) ? data.reduce((a,b)=>a+b,0)/data.length : null;
}
let cameras=[],history=[],loading=false,series,range="1h",selectedId="",queued=false;
const selector=$("#healthCamera"), metricSelect=$("#historyMetric"), plot=$("#historyPlot");
const issues={
  offline:["Camera disconnected","Check camera power, Wi-Fi and address. CamViewer is retrying."],
  stalled:["Video has stopped updating","The connection is open but no new frames arrived for at least 5 seconds. Check the camera encoder and network."],
  error:["Recording or analysis error","Check the recording drive and camera stream."],
  storage:["Low recording space","Free up space or choose another recording drive."],
  reconnect:["Repeated disconnections","Three or more drops in 15 minutes. Check camera power, signal and competing viewers."],
  fps:["Low incoming FPS","Below 10 fps. Check camera frame rate, low-light exposure and network delivery."],
  display:["Display is falling behind","Incoming FPS was healthy. Check video decoding, GPU usage and other apps."],
  written:["Recording is falling behind","The write rate is lower than the incoming rate. Check drive speed and storage errors."],
  dropped:["Display frames skipped","The player dropped over 1% of frames. Check decoder load and available GPU resources."],
  delay:["Playback buffer building","Delay increased across samples or exceeded 1 second. Check network jitter and decoder backlog."],
  loss:["Missing video packets","At least 1% of video packet numbers are missing. Check the camera stream and link stability."],
  latency:["Slow camera response","RTSP response time exceeds 250 ms. Check the camera and network load."],
  ai:["Slow AI processing","A detection took over 500 ms. Check processor usage and active detection rules."],
  moved:["Camera moved","The background shifted. Restore the original angle or check the parking zone before updating the reference."],
  blur:["Detail has decreased","Persistent softness compared with the reference. Check for dirt, condensation or focus changes."],
  blocked:["View obstructed","A large region has lost detail. Check for an object in front of the lens."],
  dark:["Image too dark","Check night vision, infrared lighting and exposure."],
  frozen:["Picture may be frozen","Repeated samples were identical for 15 seconds. Check for movement in Live."],
  glare:["Excessive glare","Large areas are very bright. Check sunlight, headlights and infrared reflections."],
  changed:["Scene has changed","The current picture differs from the reference. Verify the angle and lighting."],
};
const checks={blur:"Blur / dirty lens",moved:"Camera position",blocked:"Obstruction",dark:"Low light",frozen:"Frozen image",glare:"Glare",changed:"Scene change"};
const metrics=[
  ["fps","Incoming FPS","fps"],["display","Displayed FPS","fps"],["written","Recording FPS","fps"],
  ["dropped","Dropped frames","%"],["latency","Network latency","ms"],["loss","Packet loss","%"],
  ["delay","Video delay","ms"],["ai","AI processing","ms"],["uptime","Camera uptime","%"],
  ["gaps","Recording gaps",""],["days","Storage remaining","days"],["bitrate","Video bitrate","kbps"]
];
const older=[["score","Health score","/100"],["drops","Connection drops",""],["image_issues","Image warnings",""]];
const graphs=[["rates","Frame rates","fps"],...metrics.slice(3),...older];
for(const [id,name] of graphs)metricSelect.add(new Option(name,id));
const isNum=Number.isFinite;
function reading(n,key,unit){
  if(!isNum(n))return ["—",""];
  if(key==="bitrate")return speed(n);
  if(key==="days" && n>0 && n<1)return [Math.max(1,Math.round(n*24)),"h"];
  const decimals=unit==="fps" || key==="days" || key==="image_issues"?1:unit==="%" && n>0 && n<100?2:0;
  return [n.toFixed(decimals),unit];
}
const tones=["#56dbab","#80baff","#ffba59"];
const channels=()=>metricSelect.value==="rates"?metrics.slice(0,3):[graphs.find(g=>g[0]===metricSelect.value)];
let cursor=null;
const displayDate=(i,axis=false)=>new Date((series.first+i*series.step)*1000).toLocaleString([],{
  ...(range==="1h" || (range==="24h" && axis)?{}:{month:"short",day:"numeric"}),
  ...(axis && ["7d","30d"].includes(range)?{}:{hour:"2-digit",minute:"2-digit",hour12:false})});
function plotHistory(){
  if(!active() || !series || !plot.clientWidth)return;
  const w=plot.clientWidth,h=plot.clientHeight,dpr=window.devicePixelRatio||1,ctx=plot.getContext("2d");
  plot.width=w*dpr;plot.height=h*dpr;ctx.scale(dpr,dpr);
  const tracks=channels(),points=series.points,total=points.length;
  const values=tracks.map(([k])=>points.map(p=>p?.[k]));
  const max=Math.max(1,...values.flat().filter(isNum)),unit=tracks[0][2];
  const step=10**Math.floor(Math.log10(max/4));
  const top=["uptime","score"].includes(metricSelect.value)?100:4*step*([1,1.5,2,2.5,3,4,5,6,8,10].find(n=>4*n*step>=max)||10);
  const x=i=>40+(w-49)*i/(total-1),y=n=>h-25-(h-36)*n/top;
  ctx.font='11px "Segoe UI",sans-serif';ctx.textAlign="right";
  for(let i=0;i<=4;i++){
    const v=top*i/4;
    ctx.fillStyle="#9fb1bd";
    ctx.fillText(v>=1e6?+(v/1e6).toFixed(1)+"M":v>=1e3?+(v/1e3).toFixed(1)+"k":+v.toFixed(2),32,y(v)+3);
    ctx.strokeStyle="#2a363f";ctx.beginPath();ctx.moveTo(40,y(v));ctx.lineTo(w-9,y(v));ctx.stroke();
  }
  const labels=w<450?2:4;
  for(let i=0;i<=labels;i++){
    const index=Math.round((total-1)*i/labels);
    ctx.textAlign=!i?"left":i===labels?"right":"center";
    ctx.fillText(i===labels?"Now":displayDate(index,true),x(index),h-3);
  }
  let hasData=false;
  values.forEach((arr,n)=>{
    for(let i=0;i<total;i++){
      if(!isNum(arr[i]))continue;
      hasData=true;
      const start=i;ctx.beginPath();ctx.moveTo(x(i),y(arr[i]));
      while(isNum(arr[i+1])){i++;ctx.lineTo(x(i),y(arr[i]))}
      ctx.lineWidth=2;ctx.lineJoin="round";ctx.strokeStyle=tones[n];ctx.stroke();
      if(n===0 && i>start){
        const grad=ctx.createLinearGradient(0,0,0,h);
        grad.addColorStop(0,"#56dbab40");grad.addColorStop(1,"#56dbab02");
        ctx.lineTo(x(i),y(0));ctx.lineTo(x(start),y(0));ctx.closePath();ctx.fillStyle=grad;ctx.fill();
      }
      ctx.beginPath();ctx.arc(x(i),y(arr[i]),3,0,Math.PI*2);ctx.fillStyle=tones[n];ctx.fill();
    }
  });
  const empty=$("#historyEmpty");
  empty.hidden=hasData;
  empty.textContent=series.summary?"No readings for this metric yet":"Waiting for monitored samples";
  const i=cursor;
  if(i!=null){ctx.beginPath();ctx.strokeStyle="#b0c2d7";ctx.lineWidth=1;ctx.moveTo(x(i),6);ctx.lineTo(x(i),h-25);ctx.stroke()}
  const data=i==null?series.summary:points[i];
  const caption=i==null?(["gaps","drops"].includes(metricSelect.value)?"Total":"Average")+" · "+range:displayDate(i);
  const info=tracks.map(([key,label,units])=>label.replace(" FPS","")+" "+reading(data?.[key],key,units).join(" ").trim());
  const line=data?caption+"   ·   "+info.join("   ·   "):caption+"   ·   No data";
  if($("#historyReadout").textContent!==line)$("#historyReadout").textContent=line;
}
function chooseGraph(){
  cursor=null;
  $("#historyKey").replaceChildren(...channels().map(([k,name],i)=>{
    const label=el("span",name.replace(" FPS",""));
    label.style.setProperty("--lineColor",tones[i]);return label;
  }));
  plotHistory();
}
metricSelect.onchange=chooseGraph;
plot.onpointermove=plot.onpointerdown=e=>{
  if(!series)return;
  const n=series.points.length-1;
  cursor=Math.max(0,Math.min(n,Math.round(n*(e.clientX-plot.getBoundingClientRect().left-40)/(plot.clientWidth-49))));
  plotHistory();
};
plot.onpointerleave=plot.onblur=()=>{cursor=null;plotHistory()};
plot.onkeydown=e=>{
  if(!series || !["ArrowLeft","ArrowRight","Escape"].includes(e.key))return;
  e.preventDefault();const n=series.points.length-1;
  cursor=e.key==="Escape"?null:Math.max(0,Math.min(n,(cursor??n)+(e.key==="ArrowLeft"?-1:1)));
  plotHistory();
};
new ResizeObserver(plotHistory).observe(plot);
const hints={fps:"Stream input",display:"Last visible Live playback",written:"Successful frame writes",latency:"RTSP round trip",loss:"Video RTP sequence gaps",delay:"Live playback buffer",dropped:"Last visible Live playback",ai:"Last AI inference",days:"Continuous video estimate",bitrate:"5-second average"};
for(const [key,label] of metrics){
  const node=el("button","","healthMetric");node.dataset.metric=key;
  node.append(el("span",label),el("b"),el("small"));
  node.onclick=()=>{metricSelect.value=["fps","display","written"].includes(key)?"rates":key;chooseGraph();
    $(".pulsePanel").scrollIntoView({block:"nearest"})};
  $("#healthMetrics").append(node);
}
function detail(camera){
  for(const id of ["healthDetail","healthInsights","imageHealth"])$("#"+id).hidden=!camera;
  if(!camera)return;
  const s=camera.stream||{},live=online(camera),current=series?.summary||{};
  const score=s.score, faults=[...(s.issues||[])];
  if(series?.recent?.drops>=3 && !faults.includes("reconnect"))faults.push("reconnect");
  const tint=!isNum(score)?"var(--muted)":score>=90?"var(--live)":score>=70?"var(--active)":"var(--red)";
  $("#healthDetail").style.setProperty("--rating",tint);
  $("#scoreDial").style.setProperty("--points",(score??0)+"%");
  $("#scoreNumber").textContent=score??"—";
  $("#scoreGrade").textContent=!isNum(score)?(live?"Measuring":s.state||"Idle"):!live?s.state:score>=90?"Excellent":score>=70?"Fair":"Needs attention";
  $("#scoreCaption").textContent=s.format||"No live picture";
  const display=["display","dropped","delay"];
  for(const [key,label,unit] of metrics){
    const node=page.querySelector('[data-metric="'+key+'"]'), period=["gaps","uptime"].includes(key);
    const v=period?current[key]:live||key==="days"?s[key]:null;
    const [value,suffix]=reading(v,key,unit);
    const status=!isNum(v)?"empty":faults.includes(key) || (key==="gaps" && v>0) || (key==="days" && v<1) || (key==="uptime" && v<99)?"attention":"ok";
    node.dataset.status=status;
    node.children[1].replaceChildren(value,el("i",suffix));
    let hint=period?"Last "+range:hints[key];
    if(display.includes(key))hint=isNum(v)?duration(s.display_age)+" ago · "+(key==="delay"?"Buffer":"Live"):"Open Live to measure";
    if(key==="written" && !isNum(v))hint=writing(camera)?"Measuring…":"No active recording";
    if(key==="ai")hint=isNum(v)?duration(s.ai_age)+" ago":"Waiting for inference";
    if(!isNum(v) && ["latency","loss"].includes(key))hint="Needs RTSP samples";
    if(!live && !period && key!=="days")hint=s.state||"Idle";
    node.lastChild.textContent=hint;
    node.title=label+" · "+(hints[key]||hint)+" · View history";
  }
  const notes=faults.map(k=>k==="error"?[issues.error[0],s.error]:issues[k]).filter(Boolean);
  if(series?.save_error)notes.push(["History unavailable","Could not write camera history. Check free space and folder permissions."]);
  if(series?.recent?.gaps)notes.push(["Interrupted recording","Check the timeline around recent connection drops and verify drive health."]);
  else if(current.gaps)notes.push(["Earlier recording gaps","An interruption was detected during recording in this range. Review Playback for missing footage."]);
  const count=$("#diagnosisCount");
  count.textContent=notes.length?notes.length+" to check":live?"Clear":s.state||"Idle";
  count.classList.toggle("attention",!!notes.length);
  if(!notes.length)notes.push(live?["No issues detected","Current readings are within limits. Missing readings are excluded."]:
    ["No live measurements","Open this camera in Live to resume checks. Historical readings remain available."]);
  $("#diagnoses").replaceChildren(...notes.map(([title,text])=>{
    const item=el("div");item.append(el("b",title),el("p",text));return item;
  }));
  const img=s.image||{},fresh=live && img.age!=null && img.age<10;
  const flags=img.flags||[];
  $("#imageState").textContent=!fresh?(live?(s.image?"Waiting for a decoded picture":"Open in Live for image checks"):"No live image"):
    [img.reference?(img.saved?"Reference saved":"Session reference"):"Learning reference", "Brightness "+Math.round(img.light/255*100)+"%","Highlights "+img.glare+"%",duration(img.age)+" ago"].join("   ·   ");
  $("#imageChecks").replaceChildren(...Object.entries(checks).map(([key,name])=>{
    const check=el("span",name),flag=(fresh && flags.includes(key)) || key==="frozen" && s.state==="Stalled";
    const ready=fresh && img.samples>=3 && (!["changed","moved","blur"].includes(key)||img.reference) &&
      (key!=="moved" || img.comparable) && (key!=="frozen" || img.samples>=15);
    check.dataset.status=flag?"attention":ready?"ok":"empty";
    check.title=flag?issues[key][1]:ready?"No warning":"Waiting for enough data";
    return check;
  }));
  const alignment=$("#alignmentHint");
  alignment.hidden=!s.parking;
  const state=fresh?img.alignment:"unknown";
  alignment.textContent=state==="moved"?"Parking verification paused. Restore the view or check the parking box in Live → AI, then update the image reference.":state==="aligned"?"Parking zone aligned with the reference background.":"Parking alignment unverified. Check the camera angle and visibility.";
  alignment.classList.toggle("attention",state!=="aligned");
  $("#referenceSave").hidden=!camera.active;
  $("#referenceSave").disabled=!fresh;
  plotHistory();
}
function chart(){
  if(!active())return;
  const w=canvas.clientWidth,h=canvas.clientHeight,ratio=window.devicePixelRatio||1;
  if(!w||!h)return;
  canvas.width=Math.round(w*ratio);canvas.height=Math.round(h*ratio);
  const ctx=canvas.getContext("2d");
  ctx.scale(ratio,ratio);
  const plot=h-25,left=37,right=w-6;
  const peak=Math.max(0,...history),unit=peak>=1e6?1e6:1000;
  const step=10**Math.floor(Math.log10(Math.max(1,peak/unit)));
  const top=Math.max(1,Math.ceil(peak/unit/step*2)*step/2);
  const x=i=>left+i*(right-left)/59,y=v=>plot-(plot-10)*v/(top*unit);
  ctx.font='11px "Segoe UI",sans-serif';ctx.fillStyle="#9aabb6";ctx.textAlign="right";
  for(let n=0;n<=4;n++){
    const level=top*n/4,py=y(level*unit);
    ctx.fillText(+level.toFixed(2),left-8,py+4);
    ctx.strokeStyle="#2b363f";ctx.beginPath();ctx.moveTo(left,py);ctx.lineTo(right,py);ctx.stroke();
  }
  ctx.textAlign="left";
  ctx.fillText(unit===1e6?"Mbps":"kbps",0,h-3);
  for(const n of [60,45,30,15,0]){
    ctx.textAlign=n===60?"left":n?"center":"right";
    ctx.fillText(n?n+"s":"Now",x((60-n)*59/60),h-3);
  }
  empty.hidden=!!peak;
  const gradient=ctx.createLinearGradient(0,0,0,plot);
  gradient.addColorStop(0,"#56dbab55");gradient.addColorStop(1,"#56dbab03");
  // Missing samples are gaps, never zero bitrate measurements.
  for(let i=0;i<history.length;i++){
    if(history[i]==null)continue;
    const start=i;
    ctx.beginPath();ctx.moveTo(x(i),y(history[i]));
    while(history[i+1]!=null){i++;ctx.lineTo(x(i),y(history[i]));}
    ctx.strokeStyle="#56dbab";ctx.lineWidth=2;ctx.lineJoin="round";ctx.stroke();
    ctx.lineTo(x(i),plot);ctx.lineTo(x(start),plot);ctx.closePath();ctx.fillStyle=gradient;ctx.fill();
    ctx.beginPath();ctx.arc(x(i),y(history[i]),3,0,Math.PI*2);ctx.fillStyle="#56dbab";ctx.fill();
  }
}
function drawRows(){
  const byId=new Map([...rows.querySelectorAll(".healthLine")].map(row=>[row.dataset.id,row]));
  const selected=cameras.filter(c=>({all:true,live:online(c),idle:!c.stream,issues:problem(c)})[filter.value]);
  if(!selected.length){
    rows.replaceChildren(el("p",cameras.length?"No cameras match this filter.":"Connect a camera from Live to see its health."));
    return;
  }
  rows.querySelector("p")?.remove();
  for(const c of selected){
    const s=c.stream, state=s?.state || "Idle";
    let row=byId.get(c.id);
    if(!row){
      row=el("div","","healthLine");
      row.dataset.id=c.id;
      const open=el("button");
      open.innerHTML='<svg aria-hidden="true"><use href="#i-open"/></svg>';
      row.append(el("div"),el("div"),...["Frame rate","Bitrate","Uptime","Last drop"].map(label=>{
        const v=el("div");v.dataset.label=label;return v;
      }),open);
      rows.append(row);
    }
    byId.delete(c.id);
    const [name,stream,fps,bits,uptime,lost,open]=row.children;
    open.title="Open "+c.name+" in Live";
    open.setAttribute("aria-label",open.title);
    open.onclick=()=>window.openCameraFromHealth(c,open);
    name.replaceChildren(el("b",c.name),el("small",[c.active?"Selected":s?.monitor?"Monitored":s?"Grid":"Unmonitored",writing(c)?"Recording":"",s?.parking].filter(Boolean).join(" · ")));
    const pill=el("span",state,"healthState");pill.dataset.state=state;
    stream.replaceChildren(pill);
    if(s?.format)stream.append(el("small",s.format));
    fps.textContent=online(c)&&s.fps>0?s.fps.toFixed(1)+" fps":"—";
    const bps=rate(c);
    bits.textContent=bps==null?"—":speed(bps).join(" ");
    uptime.textContent=online(c)?duration(s.uptime):"—";
    lost.textContent=s?.lost==null?"—":duration(s.lost)+" ago";
    row.querySelector(".healthIssue")?.remove();
    const issue=s?.error || (s?.issues||[]).map(k=>issues[k]?.[0]).filter(Boolean).join(" · ");
    if(issue)row.append(el("small",issue,"healthIssue"));
  }
  for(const stale of byId.values())stale.remove();
}
function draw(){
  const live=cameras.filter(online),idle=cameras.filter(c=>!c.stream).length;
  const issues=cameras.filter(problem).length,connecting=cameras.filter(c=>c.stream?.state==="Connecting").length;
  metric("Online",live.length,"/ "+cameras.length);
  $("#healthRing").style.setProperty("--online",100*live.length/(cameras.length||1)+"%");
  $("#healthOffline").textContent=[idle?idle+" idle":"",connecting?connecting+" connecting":"",issues?issues+(issues===1?" issue":" issues"):""].filter(Boolean).join(" · ") || (live.length?"All streams live":"No cameras");
  metric("Rec",cameras.filter(writing).length);
  $("#healthMonitors").textContent=cameras.filter(c=>c.stream?.monitor).length+" monitored";
  history=Array.from({length:60},(_,i)=>{
    const n=cameras.reduce((sum,c)=>sum+(c.stream?.bits[i]||0),0);
    return n||null;
  });
  const sum=live.reduce((total,c)=>total+(rate(c)||0),0);
  metric("Speed",...(sum?speed(sum):["—"]));
  metric("Daily",...(sum?size(sum*86400/8):["—"]));
  chart();drawRows();detail(cameras.find(c=>c.id===series?.id)||cameras.find(c=>c.active)||cameras[0]);
}
async function update(){
  if(!active())return;
  if(loading){queued=true;return}
  loading=true;refresh.disabled=true;
  const warning=$("#healthWarning");
  try {
    const data=await api("/api/health?range="+range+"&camera="+encodeURIComponent(selectedId));
    if(!active() || queued)return;
    cameras=data.cameras;
    if(series?.id!==data.history?.id){cursor=null;$("#referencePrompt").hidden=true}
    series=data.history;
    if([...selector.options].some((opt,i)=>opt.value!==cameras[i]?.id || opt.text!==cameras[i]?.name) || selector.length!==cameras.length)
      selector.replaceChildren(...cameras.map(c=>new Option(c.name,c.id)));
    selector.hidden=!cameras.length;
    selector.value=series?.id||"";
    if(selectedId && !cameras.some(c=>c.id===selectedId))selectedId="";
    draw();
    warning.hidden=true;
    $("#healthTime").textContent="Updated "+new Date().toLocaleTimeString([], {hour12:false});
    {
      const disk=$("#healthDisk"),free=data.free;
      metric("Free",...(free!=null && data.available?size(free):["—"]));
      disk.textContent=!data.available?"Drive disconnected":free==null?"Free space unknown":free<1e9?"Low space · Clips paused":"Recording drive";
      disk.classList.toggle("healthIssue",!data.available || free==null || free<1e9);
    }
  }catch{
    warning.hidden=false;warning.textContent="Couldn’t refresh health. Displayed readings may be out of date.";
  }finally{loading=false;refresh.disabled=false;if(queued){queued=false;update()}}
}
refresh.onclick=update;
selector.onchange=()=>{selectedId=selector.value;$("#referencePrompt").hidden=true;update()};
for(const b of document.querySelectorAll("#historyRange button"))b.onclick=()=>{
  range=b.value;cursor=null;
  for(const r of b.parentNode.children)r.setAttribute("aria-pressed",r===b);
  update();
};
$("#referenceSave").onclick=()=>{$("#referencePrompt").hidden=false;$("#cancelReference").focus()};
$("#cancelReference").onclick=()=>{$("#referencePrompt").hidden=true;$("#referenceSave").focus()};
$("#confirmReference").onclick=async()=>{
  const b=$("#confirmReference");b.disabled=true;
  try{
    await api("/api/health/reference",{id:series?.id});
    $("#referencePrompt").hidden=true;toast("Image reference updated.");update();
  }catch(e){toast(e.message)}finally{b.disabled=false}
};
chooseGraph();
filter.onchange=drawRows;
new ResizeObserver(chart).observe(canvas);
document.addEventListener("page",update);
document.addEventListener("visibilitychange",update);
setInterval(update,2000);
update();
})();
