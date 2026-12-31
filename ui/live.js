// Live video: the camera's own H.264 or H.265 pictures, played by the browser's video player.
function videoHelp(type) {
  if (!type.includes("hvc1")) return "This device cannot play the camera's video format.";
  return "The camera sends H.265 video, which this device cannot play yet. "+(/Windows/.test(navigator.userAgent) ? "Install “HEVC Video Extensions” from the Microsoft Store, then restart CamViewer." : /Android/.test(navigator.userAgent) ? "Update Android System WebView in the Play Store. Some phones have no H.265 support." : "Try another browser.");
}
(() => {
let attempt = 0;
async function connect() {
  // The grid has its own video. The page starts this one again when the user leaves the grid.
  if (document.body.dataset.page==="grid") { attempt++; return img.stop?.(); }
  window.endReplay?.();
  const mine = ++attempt, control = new AbortController();
  img.stop?.();
  img.stop = () => control.abort();
  let source, address;
  try {
    const response = await fetch("/api/live",{signal:control.signal});
    if (!response.ok) throw Error("No video yet");
    const type = 'video/mp4; codecs="'+response.headers.get("X-Codec")+'"';
    if (!window.MediaSource?.isTypeSupported(type)) { videoProblem = videoHelp(type); throw Error(videoProblem); }
    source = new MediaSource();
    address = img.src = URL.createObjectURL(source);
    await new Promise(done => source.addEventListener("sourceopen",done,{once:true}));
    const buffer = source.addSourceBuffer(type), reader = response.body.getReader();
    const settled = () => new Promise((done,fail) => {
      function finish(e){
        buffer.removeEventListener("error",finish);
        buffer.removeEventListener("updateend",finish);
        if(e.type==="error") fail(Error("Video error"));else done();
      }
      buffer.addEventListener("updateend",finish);
      buffer.addEventListener("error",finish);
    });
    while (mine===attempt) {
      const {value,done} = await reader.read();
      if (done) break;
      try {buffer.appendBuffer(value)}
      catch(e){
        if(e.name!=="QuotaExceededError" || !buffer.buffered.length)throw e;
        const end=buffer.buffered.end(buffer.buffered.length-1);
        const trim=(end+buffer.buffered.start(0))/2;
        if(img.currentTime<trim+1)window.endReplay?.();
        buffer.remove(0,trim);
        await settled();
        buffer.appendBuffer(value);
      }
      await settled();
      if (!buffer.buffered.length) continue;
      const end = buffer.buffered.end(buffer.buffered.length-1), behind = end-img.currentTime;
      // Stay close to now: jump when far behind, otherwise catch up gently.
      if (window.replaying && behind<.4) window.endReplay();
      if (!window.replaying && (behind>1.5 || behind<0)) img.currentTime = Math.max(0,end-.15);
      img.playbackRate = !window.replaying && behind>.45 ? 1.08 : 1;
      if (img.paused && !document.hidden) img.play().catch(() => {});
      const old = end-65;
      if (old>buffer.buffered.start(0)+10) { const cleared = settled(); buffer.remove(0,old); await cleared; }
    }
  } catch {}
  control.abort();
  if (address) URL.revokeObjectURL(address);
  if (mine!==attempt) return;
  hasFrame = false;
  updateVideo();
  setTimeout(() => { if (mine===attempt) connect(); },1000);
}
img.onplaying = img.onloadeddata = () => { hasFrame = true; updateVideo(); };
window.startStream = connect;
// Only measure regular, visible live playback. Rewind, tab throttling and the
// hidden player behind other pages would otherwise look like rendering faults.
let lastQuality;
function observeDisplay(){
  const id=current?.id;
  if(!id || document.hidden || document.body.dataset.page!=="live" || window.replaying ||
      !img.currentSrc || img.paused || img.readyState<2 || !hasFrame){lastQuality=null;return}
  const q=img.getVideoPlaybackQuality?.();
  const total=q?.totalVideoFrames ?? img.webkitDecodedFrameCount;
  const dropped=q?.droppedVideoFrames ?? img.webkitDroppedFrameCount;
  if(!Number.isFinite(total))return;
  const previous=lastQuality;
  lastQuality={id,total,dropped,attempt,at:performance.now()};
  if(!previous || previous.id!==id || previous.attempt!==attempt)return;
  const seconds=(lastQuality.at-previous.at)/1000;
  const decoded=total-previous.total, lost=dropped-previous.dropped;
  if(seconds<1 || seconds>6 || decoded<0 || lost<0 || lost>decoded)return;
  const buffered=img.buffered;
  const delay=buffered.length ? Math.max(0,buffered.end(buffered.length-1)-img.currentTime)*1000 : null;
  api("/api/health/display",{id,fps:(decoded-(lost||0))/seconds,
    dropped:decoded && Number.isFinite(lost)?100*lost/decoded:null,delay}).catch(()=>{});
}
for(const event of ["page","visibilitychange","replay"])document.addEventListener(event,()=>{lastQuality=null});
setInterval(observeDisplay,2000);
connect();
})();
