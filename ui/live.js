// Live video: the camera's own H.264 pictures, played by the browser's video player.
(() => {
let attempt = 0;
async function connect() {
  // The grid has its own video. The page starts this one again when the user leaves the grid.
  if (document.body.dataset.page==="grid") { attempt++; return img.stop?.(); }
  const mine = ++attempt, control = new AbortController();
  img.stop?.();
  img.stop = () => control.abort();
  let source, address;
  try {
    const response = await fetch("/api/live",{signal:control.signal});
    if (!response.ok) throw Error("No video yet");
    const type = 'video/mp4; codecs="'+response.headers.get("X-Codec")+'"';
    if (!window.MediaSource?.isTypeSupported(type)) { videoProblem = "This device cannot play the camera's video format."; throw Error(videoProblem); }
    source = new MediaSource();
    address = img.src = URL.createObjectURL(source);
    await new Promise(done => source.addEventListener("sourceopen",done,{once:true}));
    const buffer = source.addSourceBuffer(type), reader = response.body.getReader();
    const settled = () => new Promise((done,fail) => {
      buffer.addEventListener("updateend",done,{once:true});
      buffer.addEventListener("error",() => fail(Error("Video error")),{once:true});
    });
    while (mine===attempt) {
      const {value,done} = await reader.read();
      if (done) break;
      const ready = settled();
      buffer.appendBuffer(value);
      await ready;
      if (!buffer.buffered.length) continue;
      const end = buffer.buffered.end(buffer.buffered.length-1), behind = end-img.currentTime;
      // Stay close to now: jump when far behind, otherwise catch up gently.
      if (behind>1.5 || behind<0) img.currentTime = Math.max(0,end-.15);
      img.playbackRate = behind>.45 ? 1.08 : 1;
      if (img.paused && !document.hidden) img.play().catch(() => {});
      const old = img.currentTime-12;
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
connect();
})();
