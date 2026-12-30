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
const problem=c=>c.stream && (c.stream.error || ["Stalled","Offline"].includes(c.stream.state));
const writing=c=>c.stream?.saving || c.stream?.recording;
function rate(c){
  const data=c.stream?.bits.slice(-5).filter(v=>v!=null) || [];
  return data.length && online(c) ? data.reduce((a,b)=>a+b,0)/data.length : null;
}
let cameras=[],history=[],loading=false,diskChecked=0;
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
    const issue=s?.error || (state==="Stalled"?"No new video for "+duration(s.age):state==="Offline"?"Stream disconnected. Retrying automatically.":"");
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
  chart();drawRows();
}
async function update(){
  if(!active()||loading)return;
  loading=true;refresh.disabled=true;
  const warning=$("#healthWarning");
  try {
    const data=await api("/api/health");
    if(!active())return;
    cameras=data.cameras;
    draw();
    warning.hidden=true;
    $("#healthTime").textContent="Updated "+new Date().toLocaleTimeString([], {hour12:false});
    if(Date.now()-diskChecked>20000){
      const d=await api("/api/storage").catch(()=>null);
      diskChecked=Date.now();
      const disk=$("#healthDisk"),free=d?.free;
      metric("Free",...(free!=null && d.available?size(free):["—"]));
      disk.textContent=!d?"Storage unavailable":!d.available?"Drive disconnected":free==null?"Free space unknown":free<1e9?"Low space · Clips paused":"Recording drive";
      disk.classList.toggle("healthIssue",!d?.available || free==null || free<1e9);
    }
  }catch{
    warning.hidden=false;warning.textContent="Couldn’t refresh health. Displayed readings may be out of date.";
  }finally{loading=false;refresh.disabled=false}
}
refresh.onclick=()=>{diskChecked=0;update()};
filter.onchange=drawRows;
new ResizeObserver(chart).observe(canvas);
document.addEventListener("page",update);
document.addEventListener("visibilitychange",update);
setInterval(update,2000);
update();
})();
