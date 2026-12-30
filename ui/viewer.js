// Additional controls for the live viewer. Motion history stays in this tab.
(() => {
const dialog = $("#features"), body = $("#featureBody");
let cleanup, generation = 0;
function clear() {
  generation++;
  cleanup?.();
  cleanup = null;
  body.replaceChildren();
}
function panel(title, html) {
  clear();
  $("#featureTitle").textContent = title;
  body.innerHTML = html;
  if (!dialog.open) dialog.showModal();
  dialog.scrollTop = 0;
  return generation;
}
function note(text) {
  const p = document.createElement("p");
  p.className = "note";
  p.textContent = text;
  body.append(p);
  return p;
}
$("#dismiss").onclick = () => dialog.close();
// The close event can arrive after another panel has already opened.
dialog.onclose = () => { if (!dialog.open) clear(); };
const focusView = $("#focusView"), controls = $("#controls"), toggleControls = $("#ptzLink");
focusView.onclick = () => {
  const focused = document.body.classList.toggle("focusView");
  focusView.setAttribute("aria-pressed",focused);
  if (focused) stop();
};
toggleControls.onclick = () => {
  const expanded = controls.classList.toggle("expanded");
  toggleControls.setAttribute("aria-expanded",expanded);
  if (!expanded) { stop(); return; }
  const target = matchMedia("(max-width:720px)").matches ? $("#ptzCard") : controls;
  target.scrollIntoView({block:"start", behavior:matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth"});
};
$("#home").onclick = () => {
  const id = panel("PTZ home", '<p class="note">Use the camera&rsquo;s home position as a reference point. This does not recalibrate the motors.</p>');
  if (!ptzReady) return note("Connect a camera with ONVIF pan and tilt controls first.");
  const result = note("Your camera must support ONVIF home commands.");
  for (const save of [false,true]) {
    const b = document.createElement("button");
    b.textContent = save ? "Set current view as home" : "Move camera to home";
    b.onclick = async () => {
      if (save && !confirm("Replace the camera’s home position with this view?")) return;
      body.querySelectorAll("button").forEach(btn => btn.disabled = true);
      try {
        await api("/api/ptz/home",{save});
        result.textContent = save ? "Home position saved." : "Home command sent.";
      } catch(e) { result.textContent = e.message; }
      if (id === generation) body.querySelectorAll("button").forEach(btn => btn.disabled = false);
    };
    body.append(b);
  }
};
async function lighting(mode) {
  const id = panel("Day / night", '<p class="note">Checking the camera&rsquo;s infrared filter…</p>');
  try {
    const data = await api("/api/day-night",mode ? {mode} : undefined);
    if (id !== generation) return;
    body.replaceChildren();
    note("Switch the camera’s infrared filter. This affects all viewers.");
    for (const value of data.modes) {
      const b = document.createElement("button");
      b.textContent = {ON:"Day",OFF:"Night",AUTO:"Automatic"}[value];
      b.classList.toggle("selected",data.mode === value);
      b.onclick = () => lighting(value);
      body.append(b);
    }
  } catch(e) { if (id === generation) body.textContent = e.message; }
}
$("#light").onclick = () => lighting();

const defaults = {brightness:100,contrast:100,saturation:100,mirror:false,invert:false};
let settings = {...defaults};
try { Object.assign(settings,JSON.parse(localStorage.getItem("cam-image"))); } catch {}
let tracking = false, alarm = false, sensitivity = 50;
let target = [50,50], lastMotion = 0;

// Zoom happens on this screen: the picture is enlarged, the camera keeps still.
const MAX_ZOOM = 8, video = $("#video");
let zoom = 1, panX = 0, panY = 0;
const limit = (v,size,scale) => Math.max(-size*(scale-1)/2,Math.min(size*(scale-1)/2,v));
/** Zoom while keeping the spot under (x, y) in place. Defaults to the middle. */
function zoomTo(next,x,y) {
  const box = video.getBoundingClientRect();
  const px = x===undefined ? 0 : x-box.left-box.width/2, py = y===undefined ? 0 : y-box.top-box.height/2;
  next = Math.max(1,Math.min(MAX_ZOOM,next));
  if (next < 1.02) next = 1;
  panX = limit(px-(px-panX)*next/zoom,box.width,next);
  panY = limit(py-(py-panY)*next/zoom,box.height,next);
  zoom = next;
  render();
}
$("#zoomReset").onclick = () => zoomTo(1);
let zoomFrame;
function endZoom() {
  cancelAnimationFrame(zoomFrame);
  document.querySelectorAll("[data-zoom]").forEach(b => b.classList.remove("held"));
}
for (const button of document.querySelectorAll("[data-zoom]")) {
  const way = +button.dataset.zoom;
  button.addEventListener("pointerdown",e => {
    if (e.button) return;
    button.setPointerCapture(e.pointerId);
    button.classList.add("held");
    zoomTo(zoom*(way>0 ? 1.2 : 1/1.2));
    let last = performance.now();
    const began = last;
    const step = now => {
      if (now-began > 250) zoomTo(zoom*Math.exp(way*(now-last)/900));
      last = now;
      zoomFrame = requestAnimationFrame(step);
    };
    zoomFrame = requestAnimationFrame(step);
  });
  for (const type of ["pointerup","pointercancel","lostpointercapture"]) button.addEventListener(type,endZoom);
  button.addEventListener("keydown",e => {
    if (e.key==="Enter" || e.key===" ") { e.preventDefault(); zoomTo(zoom*(way>0 ? 1.4 : 1/1.4)); }
  });
}
window.addEventListener("blur",endZoom);
video.addEventListener("wheel",e => {
  if (!live || !hasFrame) return;
  if (zoom===1 && e.deltaY>0) return;      // let the page scroll
  e.preventDefault();
  zoomTo(zoom*Math.exp(-Math.max(-120,Math.min(120,e.deltaY))/300),e.clientX,e.clientY);
},{passive:false});
const fingers = new Map();
let spread = 0;
const gap = () => { const [a,b] = [...fingers.values()]; return Math.hypot(a.x-b.x,a.y-b.y); };
video.addEventListener("pointerdown",e => {
  if (e.button || e.target.closest("button")) return;
  fingers.set(e.pointerId,{x:e.clientX,y:e.clientY});
  if (fingers.size===2) spread = gap();
  if (zoom>1 || fingers.size===2) video.setPointerCapture(e.pointerId);
  video.classList.add("dragging");
});
video.addEventListener("pointermove",e => {
  const was = fingers.get(e.pointerId);
  if (!was) return;
  fingers.set(e.pointerId,{x:e.clientX,y:e.clientY});
  const share = fingers.size;
  panX += (e.clientX-was.x)/share;
  panY += (e.clientY-was.y)/share;
  if (share===2) {
    const now = gap(), [a,b] = [...fingers.values()];
    zoomTo(zoom*now/(spread || now),(a.x+b.x)/2,(a.y+b.y)/2);
    spread = now;
  } else zoomTo(zoom);
});
for (const type of ["pointerup","pointercancel"]) video.addEventListener(type,e => {
  fingers.delete(e.pointerId);
  if (!fingers.size) video.classList.remove("dragging");
});
video.addEventListener("dblclick",e => {
  if (live && hasFrame && !e.target.closest("button")) zoomTo(zoom>1 ? 1 : 2.5,e.clientX,e.clientY);
});
document.addEventListener("keydown",e => {
  if (document.body.dataset.page!=="live" || $("dialog[open]") || /INPUT|SELECT/.test(e.target.tagName) || e.ctrlKey || e.metaKey) return;
  if (e.key==="+" || e.key==="=") zoomTo(zoom*1.4);
  else if (e.key==="-") zoomTo(zoom/1.4);
  else if (e.key==="0") zoomTo(1);
});
new ResizeObserver(() => zoomTo(zoom)).observe(video);
function render() {
  const {brightness,contrast,saturation,mirror,invert} = settings;
  const filter = 'brightness('+brightness+'%) contrast('+contrast+'%) saturate('+saturation+'%)';
  const x = (mirror ? -1 : 1)*(invert ? -1 : 1), y = invert ? -1 : 1;
  const subject=motion.zoom && !window.replaying && window.aiSubject;
  const following=!!subject || (tracking && Date.now()-lastMotion < 3500 && !window.replaying);
  const scale = subject ? Math.max(zoom,subject.zoom) : following ? Math.max(1.65,zoom) : zoom;
  const w = video.clientWidth, h = video.clientHeight;
  const fit=Math.min(w/(img.videoWidth||w||1),h/(img.videoHeight||h||1));
  const focus=subject ? [50+(subject.x-.5)*100*fit*img.videoWidth/(w||1),50+(subject.y-.5)*100*fit*img.videoHeight/(h||1)] : target;
  const left = following ? limit(x*(50-focus[0])/100*w*scale,w,scale) : panX;
  const top = following ? limit(y*(50-focus[1])/100*h*scale,h,scale) : panY;
  video.classList.toggle("zoomed",zoom>1);
  video.classList.toggle("following",following);
  $("#zoomReset").hidden = zoom===1 || !live;
  $("#zoomLevel").textContent = zoom.toFixed(1)+"×";
  img.style.filter = filter;
  img.style.transform = 'translate('+left+'px,'+top+'px) scale('+x*scale+','+y*scale+')';
  $("#people").style.transform = $("#thermal").style.transform = img.style.transform;
  // Position labels in screen pixels so they remain upright at any zoom or mirror setting.
  for (const label of $("#subjectNames").children) {
    const [l,t,r,b]=label.area;
    const px=w/2+left+x*((l+r)/2-.5)*fit*img.videoWidth*scale;
    const py=h/2+top+y*((y>0?t:b)-.5)*fit*img.videoHeight*scale;
    const bottom=py+(b-t)*fit*img.videoHeight*scale;
    label.hidden=bottom<0 || py>h || px<0 || px>w;
    label.style.left=Math.max(34,Math.min(w-34,px))+"px";
    label.style.top=Math.max(26,py-4)+"px";
  }
  if ($("#preview")) {
    $("#preview").style.filter = filter;
    $("#preview").style.transform = 'scale('+x+','+y+')';
  }
  $("#invert").setAttribute("aria-pressed",!!invert);
  $("#track").setAttribute("aria-pressed",tracking || alarm);
  const badge = $("#monitor");
  badge.hidden = !live || (!alarm && !tracking);
  badge.textContent = Date.now()-lastMotion < 1500 ? "Motion detected" :
    [alarm && "Alarm on",tracking && "Tracking"].filter(Boolean).join(" · ");
}
function saveImage() {
  try { localStorage.setItem("cam-image",JSON.stringify(settings)); } catch {}
  render();
}
$("#invert").onclick = () => { settings.invert = !settings.invert; saveImage(); };
function adjust() {
  panel("Image settings",'<p class="note">Changes apply to this browser. Recordings and snapshots keep the original picture.</p>');
  if (live && hasFrame) {
    const canvas = document.createElement("canvas");
    canvas.id = "preview";
    canvas.width = 480;
    canvas.height = Math.round(480*img.videoHeight/img.videoWidth) || 270;
    body.prepend(canvas);
    const draw = () => canvas.getContext("2d").drawImage(img,0,0,canvas.width,canvas.height);
    draw();
    const timer = setInterval(draw,250);
    cleanup = () => clearInterval(timer);
  }
  for (const key of ["brightness","contrast","saturation"]) {
    const label = document.createElement("label");
    label.innerHTML = '<span></span><input type="range" min="0" max="200">';
    const slider = label.lastChild;
    slider.value = settings[key];
    slider.oninput = () => {
      settings[key] = +slider.value;
      label.firstChild.textContent = key[0].toUpperCase()+key.slice(1)+" · "+slider.value+"%";
      saveImage();
    };
    body.append(label);
    slider.oninput();
  }
  const options = document.createElement("div");
  options.className = "options";
  options.innerHTML = '<label><input type="checkbox"> Mirror horizontally</label><button>Reset image</button>';
  body.append(options);
  const check = options.querySelector("input");
  check.checked = settings.mirror;
  check.onchange = () => { settings.mirror = check.checked; saveImage(); };
  options.querySelector("button").onclick = () => { settings = {...defaults}; saveImage(); adjust(); };
}
$("#adjust").onclick = adjust;

// Boxes around people, and the siren that sounds for them. The app looks, this page only draws.
const people = $("#people"), sirenAuto = $("#sirenAuto");
const names=$("#subjectNames");
function drawNames(list,animals){
  let i=0;
  function name(text,area){
    const node=names.children[i++] || names.appendChild(document.createElement("span"));
    node.textContent=text;
    node.className=text==="Animal"?"animal":"";
    node.area=area;
  }
  if(motion.labels){
    for(const [,area] of list)name("Person",area);
    for(const area of animals)name("Animal",area);
  }
  while(names.children.length>i)names.lastChild.remove();
}
function clearDetections(){drawPeople([]);names.replaceChildren()}
document.addEventListener("replay",clearDetections);
document.addEventListener("page",clearDetections);
let sirenError = "";
function drawPeople(list) {
  const w = img.videoWidth, h = img.videoHeight;
  const none = !list.length || !w;
  people.toggleAttribute("hidden",none);        // drawings have no "hidden" of their own
  if (none) return people.replaceChildren();
  people.setAttribute("viewBox","0 0 "+w+" "+h);
  const kept = new Map([...people.children].map(r => [r.dataset.number,r]));
  for (const [number,[l,t,r,b]] of list) {
    const box = kept.get(""+number) || people.appendChild(document.createElementNS("http://www.w3.org/2000/svg","rect"));
    kept.delete(""+number);
    box.dataset.number = number;
    Object.assign(box.style,{x:l*w+"px",y:t*h+"px",width:(r-l)*w+"px",height:(b-t)*h+"px"});
  }
  for (const gone of kept.values()) gone.remove();
}
async function lookForPeople() {
  let pause = 1000;
  if (document.body.dataset.page==="live" && !document.hidden && (motion.labels || motion.highlight || motion.siren || motion.zoom)) {
    try {
      const s = await api("/api/people");
      const show=live && hasFrame && !window.replaying && document.body.dataset.page==="live";
      const list=show ? s.people : [];
      drawNames(list,show ? s.animals||[] : []);
      drawPeople(motion.highlight ? list : []);
      const hit=list.find(p=>p[0]===window.aiSubject?.id) || list[0];
      if (hit && motion.zoom) {
        const [id,[l,t,r,b]]=hit;
        window.aiSubject={id,x:(l+r)/2,y:(t+b)/2,zoom:Math.max(1.15,Math.min(3.5,.8/Math.max(.1,b-t,r-l)))};
      } else window.aiSubject=null;
      render();
      sirenAuto.hidden = !s.siren;
      if (s.error && s.error!==sirenError) toast("Siren: "+s.error);
      sirenError = s.error;
      pause = 250;
    } catch { clearDetections(); }
  } else { if(window.aiSubject){ window.aiSubject=null; render(); } clearDetections(); sirenAuto.hidden = true; }
  setTimeout(lookForPeople,pause);
}
lookForPeople();
sirenAuto.onclick = async e => {
  e.stopPropagation();
  sirenAuto.disabled = true;
  try { await api("/api/siren",{}); toast("Siren stopped until this person has gone"); } catch (x) { toast(x.message); }
  sirenAuto.disabled = false;
};

const history = window.motionHistory = [], sample = document.createElement("canvas");
sample.width = 160; sample.height = 90;
const ctx = sample.getContext("2d",{willReadFrequently:true});
let previous, audio, lastAlert = 0, lastEvent = 0;
function chime() {
  if (!audio) return;
  const tone = audio.createOscillator(), volume = audio.createGain();
  tone.frequency.value = 780;
  volume.gain.value = .15;
  volume.gain.exponentialRampToValueAtTime(.001,audio.currentTime+.45);
  tone.connect(volume).connect(audio.destination);
  tone.start(); tone.stop(audio.currentTime+.45);
}
function motionOptions() {
  panel("Motion alerts",'<label><input type="checkbox" id="sound"> Sound an alarm on this device</label>'+
    '<label><input type="checkbox" id="follow"> Follow motion with digital zoom</label>'+
    '<label>Sensitivity<input type="range" min="1" max="100" id="sensitivity"></label>');
  note("Keep this tab visible. Changes in light or camera movement can trigger alerts. Tracking crops the live view without moving the camera.");
  $("#sound").checked = alarm;
  $("#follow").checked = tracking;
  $("#sensitivity").value = sensitivity;
  $("#sensitivity").oninput = e => sensitivity = +e.target.value;
  $("#sound").onchange = async e => {
    alarm = e.target.checked;
    if (alarm) {
      try {
        audio ||= new AudioContext();
        await audio.resume();
        chime();
      } catch {
        alarm = false;
        e.target.checked = false;
        note("Audio is unavailable in this browser.");
      }
    }
    render();
  };
  $("#follow").onchange = e => { tracking = e.target.checked; render(); };
}
$("#track").onclick = motionOptions;
setInterval(() => {
  if (window.replaying || !live || !hasFrame || !(tracking || alarm) || document.hidden) {
    previous = null;
    if (lastMotion || !$("#monitor").hidden) { lastMotion = 0; render(); }
    return;
  }
  ctx.drawImage(img,0,0,160,90);
  const pixels = ctx.getImageData(0,0,160,90).data;
  let count = 0, sx = 0, sy = 0;
  if (previous) {
    for (let i=0;i<pixels.length;i+=4) {
      if (Math.abs(pixels[i+1]-previous[i+1]) < 50-sensitivity*.32) continue;
      count++;
      sx += (i/4)%160;
      sy += Math.floor(i/640);
    }
  }
  previous = pixels;
  const now = Date.now(), area = count/144;
  if (area > 4.1-sensitivity*.039 && area < 70) {
    lastMotion = now;
    target = [sx/count/1.6,sy/count/.9];
    if (now-lastEvent > 5000) {
      history.unshift({image:sample.toDataURL("image/jpeg"),area:area.toFixed(1),time:new Date().toLocaleTimeString()});
      if (history.length>30) history.pop();
      lastEvent = now;
    }
    if (alarm && now-lastAlert>8000) { chime(); lastAlert = now; }
  }
  render();
},300);
render();

// ---------- cameras ----------
const coverKey = id => "cam-cover-"+id;
function keepCover() {
  if (!live || !hasFrame || !current) return;
  try {
    const c = document.createElement("canvas");
    c.width = 192; c.height = 108;
    c.getContext("2d").drawImage(img,0,0,192,108);
    localStorage.setItem(coverKey(current.id),c.toDataURL("image/jpeg",.7));
  } catch {}
}
async function cameras() {
  keepCover();
  const id = panel("Cameras","");
  try {
    const {cameras:list,server} = await api("/api/cameras"), v380 = server==="v380";
    if (id!==generation) return;
    if (v380) $("#featureTitle").textContent = "Cameras on V380";
    for (const camera of list) {
      const row = document.createElement("div"), pick = document.createElement("button");
      row.className = "cameraRow";
      const cover = localStorage.getItem(coverKey(camera.cover || camera.id));
      const picture = document.createElement(cover ? "img" : "div"), text = document.createElement("span"), small = document.createElement("small");
      picture.className = "cover";
      if (cover) { picture.src = cover; picture.alt = ""; }
      text.textContent = camera.name;
      small.textContent = v380 ? camera.ip+(camera.old ? " · Older model" : "")+(camera.active ? " · Viewing now" : "") : camera.active ? "Viewing now" : camera.ip || "Custom address";
      text.append(small);
      pick.append(picture,text);
      pick.classList.toggle("selected",camera.active);
      pick.onclick = async () => {
        if (camera.active) return dialog.close();
        if (recording && !confirm("Switching cameras stops the recording. Continue?")) return;
        try {
          await api("/api/cameras/select",{id:camera.id});
          dialog.close();
          current = null; reconnect();
        } catch(e) { toast(e.message); }
      };
      row.append(pick);
      if (!v380) {
        const tool = (icon,what,onclick) => {
          const b = document.createElement("button");
          b.innerHTML = '<svg aria-hidden="true"><use href="#i-'+icon+'"/></svg>';
          b.setAttribute("aria-label",what+" "+camera.name);
          b.title = what;
          b.onclick = onclick;
          row.append(b);
          return b;
        };
        if (camera.active) tool("settings","Edit",() => { dialog.close(); $("#setup").click(); });
        const remove = tool("trash","Remove",async () => {
          if (!confirm('Remove "'+camera.name+'" from CamViewer? Its address and password are deleted. Its recordings stay on this device.')) return;
          remove.disabled = true;
          try { await api("/api/cameras/remove",{id:camera.id}); }
          catch(e) { remove.disabled = false; return toast(e.message); }
          localStorage.removeItem(coverKey(camera.id));
          toast(camera.name+" removed");
          if (camera.active) { hasFrame = false; current = null; reconnect(); }
          if (list.length>1) cameras(); else dialog.close();
        });
        remove.classList.add("danger");
      }
      body.append(row);
    }
    if (v380) {
      const again = document.createElement("button");
      again.textContent = "Refresh list";
      again.onclick = async () => {
        again.disabled = true;
        try { await api("/api/v380/refresh",{}); if (id===generation) cameras(); }
        catch(e) { toast(e.message); again.disabled = false; }
      };
      body.append(again);
      note("These are the cameras on your V380 account.");
      return;
    }
    const add = document.createElement("button");
    add.className = "btn";
    add.textContent = "Add camera";
    add.onclick = () => { dialog.close(); openSettings(true); };
    body.append(add);
    if (list.length>1) note("Use the AI tab to keep a saved camera recording people when you switch views.");
  } catch(e) { if (id===generation) body.textContent = e.message; }
}
$("#cameraMenu").onclick = cameras;

// ---------- server ----------
window.useServer = async to => {
  const r = await api("/api/server",{to});
  if (dialog.open) dialog.close();
  current = null; reconnect(); refresh();
  if (!r.picked) cameras();
};
async function servers() {
  const id = panel("Server","");
  try {
    const [s,pair,v380] = await Promise.all([api("/api/status"),api("/api/link"),api("/api/v380")]);
    if (id!==generation) return;
    const spare = [pair.home && "your home PC",v380.on && v380.chosen && "V380"].filter(Boolean).join(", then ");
    const rows = [
      ["local","link","Directly to the camera on your network"+(spare ? ". If it can’t be reached: "+spare : ""),true],
      ["home","home",pair.home ? "Through "+pair.home : pair.can_host ? "Not paired. Pair a phone, or connect this "+(mac ? "Mac" : "PC")+" to the one at home" : "Not paired. Set up with a code from your home PC",!!pair.home],
      ["v380","image",v380.ended ? "V380 ended the sign-in. Sign in again" : v380.signed_in ? "Signed in as "+v380.account+". Shows the smaller picture" : "Not signed in. Set up with your V380 account",v380.signed_in && !v380.ended]];
    for (const [to,icon,detail,ready] of rows) {
      const row = document.createElement("button"), text = document.createElement("span"), small = document.createElement("small");
      row.className = "serverRow";
      row.classList.toggle("selected",s.server===to);
      if (s.server===to) row.setAttribute("aria-current","true");
      row.innerHTML = '<svg aria-hidden="true"><use href="#i-'+icon+'"/></svg>';
      text.textContent = SERVERS[to]+(to==="local" ? " (default)" : "");
      small.textContent = detail;
      text.append(small); row.append(text);
      row.onclick = async () => {
        if (s.server===to && ready) return dialog.close();
        if (!ready) { dialog.close(); return window.setUpServer(to); }
        if (recording && !confirm("Switching servers stops the recording. Continue?")) return;
        row.disabled = true;
        try { await window.useServer(to); } catch(e) { toast(e.message); row.disabled = false; }
      };
      const line = document.createElement("div");
      line.className = "cameraRow";
      line.append(row);
      if (to!=="local") {
        const gear = document.createElement("button");
        gear.title = SERVERS[to]+" settings";
        gear.setAttribute("aria-label",gear.title);
        gear.innerHTML = '<svg aria-hidden="true"><use href="#i-settings"/></svg>';
        gear.onclick = () => { dialog.close(); window.setUpServer(to,false); };
        line.append(gear);
      }
      body.append(line);
    }
  } catch(e) { if (id===generation) body.textContent = e.message; }
}
$("#serverMenu").onclick = servers;
})();
