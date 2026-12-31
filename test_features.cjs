// Optional integration test. Build the release "serve" example first.
// Point CHROME, FFMPEG and FFPROBE to installed tools and install playwright-core in target/browser.
// Only loopback cameras and a temporary profile are used. To exercise the full AI
// pipeline instead, set CAMVIEWER_PERSON_CLIP to a local video of a person entering.
const {chromium}=require('./target/browser/node_modules/playwright-core'),assert=require('assert'),net=require('net'),{spawn,execFileSync}=require('child_process'),fs=require('fs'),path=require('path');
const personClip=process.env.CAMVIEWER_PERSON_CLIP;
const healthTest=process.env.HEALTH_TEST;
let departed=false,disconnected=false;
const feeds=new Set();
const ff=process.env.FFMPEG||path.resolve("target/browser/node_modules/@ffmpeg-installer/win32-x64/ffmpeg.exe");
const probe=process.env.FFPROBE||path.resolve("target/browser/node_modules/@ffprobe-installer/win32-x64/ffprobe.exe");
const work=fs.mkdtempSync(path.resolve("target/browser/run-")),folder=path.join(work,"recordings");fs.mkdirSync(folder);
if(personClip) process.on("exit",()=>fs.rmSync(work,{recursive:true,force:true,maxRetries:4}));
console.log(work);
const stamp="2026-12-24_09-12-15_000001";
const run=(args)=>execFileSync(ff,["-loglevel","error","-y",...args],{cwd:work,windowsHide:true});
if(personClip) {
  assert(fs.statSync(personClip).isFile());
  run(["-i",path.resolve(personClip),"-an","-vf","fps=12,tpad=start=36:start_mode=clone","-t","40","-vcodec","libx264","-preset","veryfast","-bf","0","-pix_fmt","yuv420p","-g","12","-x264opts","aud=1:scenecut=0:slice-max-size=32000","-f","h264","film.bin"]);
} else run(["-f","lavfi","-i","testsrc2=size=480x270:rate=12",...(healthTest?["-vf","drawbox=x=0:y=0:w=iw:h=ih:color=gray:t=fill:enable='gte(t,3)'"]:[]),"-t","4","-an","-vcodec","libx264","-preset","ultrafast","-g","12","-x264opts","aud=1:scenecut=0","-f","h264","film.bin"]);
run(["-f","lavfi","-i","sine=frequency=420:sample_rate=16000","-t","4","-ac","1","-c:a","aac","-f","adts","tone.bin"]);
const first="motion_"+stamp+".mp4";
if(!personClip){
 run(["-r","12","-i","film.bin","-i","tone.bin","-c","copy","recordings/"+first]);
 fs.writeFileSync(path.join(folder,first.replace(".mp4",".json")),JSON.stringify({tags:["Person","Tripwire +"],count:2,seconds:4}));
}
const pcm=process.env.SOUND==="pcm";
const raw=fs.readFileSync(path.join(work,"film.bin")).toString("latin1").split(/\x00\x00\x00?\x01/).slice(1).map(x=>Buffer.from(x,"latin1")),frames=[],sounds=[];
for(const nal of raw){if((nal[0]&31)===9)frames.push([]);frames.at(-1).push(nal)}
const aac=fs.readFileSync(path.join(work,"tone.bin"));
for(let i=0;i<aac.length;){const len=((aac[i+3]&3)<<11)|(aac[i+4]<<3)|(aac[i+5]>>5);assert(len>=7);sounds.push(aac.slice(i+7,i+len));i+=len}
const server=net.createServer(socket=>{
 if(disconnected)return socket.destroy();
 feeds.add(socket);
 socket.on("close",()=>feeds.delete(socket));
 let inc="",interval,n=0,j=0,seq=[0,0],clearFrame=false;
 const send=(ch,mark,data,time)=>{
   const b=Buffer.alloc(16);b[0]=36;b[1]=ch;b.writeUInt16BE(data.length+12,2);b[4]=128;b[5]=96+ch/2+(mark?128:0);b.writeUInt16BE((seq[ch/2]++)%65536,6);b.writeUInt32BE(time,8);b.writeUInt32BE(ch+1,12);socket.write(Buffer.concat([b,data]));
 };
 function tick(){
  if(n%12===0 && departed)clearFrame=true;
  const f=frames[healthTest ? (clearFrame ? 36+n%12 : n%36) : n%frames.length];
  for(const nal of f)send(0,nal===f.at(-1),nal,n*7500);
  n++;
  if(pcm){
    while(j*160<n*8000/12){
        const samples=Buffer.alloc(320);
        for(let k=0;k<160;k++)samples.writeInt16BE(Math.round(9000*Math.sin((160*j+k)*.3)),k*2);
        send(2,true,samples,j++*160)
    }
    return;
  }
  while(j*1024<n*16000/12){const a=sounds[j%sounds.length],len=Buffer.alloc(4);len.writeUInt16BE(16);len.writeUInt16BE(a.length*8,2);send(2,true,Buffer.concat([len,a]),j++*1024)}
 }
 socket.on("error",()=>{}).on("close",()=>clearInterval(interval)).on("data",d=>{
  inc+=d;
  while(inc.includes("\r\n\r\n")){
   const at=inc.indexOf("\r\n\r\n"),req=inc.slice(0,at);inc=inc.slice(at+4);
   const cseq=req.match(/CSeq: *(\d+)/i)?.[1]||1;
   const body=req.startsWith("DESCRIBE")?"v=0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\na=control:track1\r\nm=audio 0 RTP/AVP 97\r\na=rtpmap:97 MPEG4-GENERIC/16000/1\r\na=control:track2\r\n".replace("MPEG4-GENERIC/16000",pcm?"L16/8000":"MPEG4-GENERIC/16000"):"";
   const tr=req.match(/Transport: *(.+)/i);
   socket.write("RTSP/1.0 200 OK\r\nCSeq: "+cseq+"\r\nSession: test\r\n"+(tr?"Transport: "+tr[1]+"\r\n":"")+"Content-Length: "+body.length+"\r\n\r\n"+body);
   if(req.startsWith("PLAY"))interval=setInterval(tick,83);
  }
 });
});
let browser,engine;
(async()=>{
 await new Promise(r=>server.listen(0,'127.0.0.1',r));
 const cam=(id,name)=>({id,name,ip:"",rtsp_url:"rtsp://127.0.0.1:"+server.address().port+"/live/ch00_0",user:"",password:"",onvif_port:8899,lan_password:"",v380_number:""});
 const settings=personClip ?
   {motion_people:true,person_highlight:true,person_siren:true,analytics:{main:{vehicles:true,animals:true,zoom:true,heat:true}}} :
   {others:[cam("aabbccdd","Porch"),cam("11112222","Driveway")],analytics:{aabbccdd:{monitor:true}}};
 fs.writeFileSync(path.join(work,"config.json"),JSON.stringify({...cam("main","Gate"),local_audio:true,motion_clips:!healthTest,...settings}));
 engine=spawn(process.env.CAMVIEWER_SERVE||"target/release/examples/serve.exe",[work],{windowsHide:true});engine.stderr.on("data",b=>console.error(b.toString()));
 const addr=await new Promise((r,j)=>{engine.stdout.once("data",b=>r(b.toString().trim()));engine.on("error",j)});
 browser=await chromium.launch({executablePath:process.env.CHROME||"C:/Program Files/Google/Chrome/Application/chrome.exe",headless:true,args:["--mute-audio","--autoplay-policy=no-user-gesture-required","--use-fake-device-for-media-stream","--use-fake-ui-for-media-stream"]});
 const page=await browser.newPage({viewport:{width:1400,height:890}});page.setDefaultTimeout(11000);
 const errors=[];page.on("pageerror",e=>{console.log(e.stack);errors.push(e.message)});
 // Use a simulated SD card controller to verify quality labels and hardware request values.
 let cardQuality=1;
 await page.route("**/api/camera/read",route=>route.fulfill({json:{record_quality:cardQuality,sd_status:1,sd_capacity:"4096|0|800"}}));
 await page.route("**/api/camera/set",route=>{
   const b=route.request().postDataJSON();
   if(b.name!=="record_quality")return route.abort();
   cardQuality=b.value;
   return route.fulfill({json:{record_quality:cardQuality}});
 });
 await page.goto(addr,{waitUntil:"domcontentloaded"});
 const api=(p,b)=>page.evaluate(([p,b])=>api(p,b),[p,b]);
 if(personClip){
   // Poll the resolved response. A pending fetch Promise itself is truthy.
   const waitForApi=async (url,ready)=>{
     for(let n=0;n<100;n++){
       const data=await api(url);
       if(ready(data))return data;
       await page.waitForTimeout(100);
     }
     assert.fail("Timed out waiting for "+url);
   };
   // No camera IP is set, so the guard can request the siren but cannot sound it.
   assert.equal((await api("/api/people")).error,"");
   await page.waitForSelector("#people rect",{state:"visible",timeout:45000});
   console.log("Live highlight visible");
   await waitForApi("/api/people",s=>s.error==="Connect your camera first.");
   console.log("Person triggered the automatic siren request");
   assert((await api("/api/heat")).cells.some(x=>x>0));
   await api("/api/analytics",{id:"main",options:{}});
   await api("/api/motion",{on:false});
   await waitForApi("/api/status",({motion})=>motion.saved>0 && !motion.saving);
   const {clips}=await api("/api/clips");
   console.log("Saved events",clips.map(({tags,count,seconds})=>({tags,count,seconds})));
   const clip=clips.find(c=>c.motion && c.count>0 && c.tags.includes("Person"));
   assert(clip && clip.seconds>0,"Expected a new recording tagged Person");
   assert(fs.statSync(path.join(folder,"thumbs",clip.name+".jpg")).size>1024);
   run(["-i",path.join(folder,clip.name),"-frames:v","1","-f","null","-"]);
   console.log("People-only recording decoded, thumbnail saved, heatmap updated");
   assert.deepEqual(errors,[]);
   return;
 }
 const shot=async name=>page.screenshot({path:path.join(work,name+".png")});
 const click=id=>page.click("#"+id);
 if(process.env.DRIVE_TEST){
   await require("./test_drive.cjs")({page,click,folder,first,work,api,shot});
   assert.deepEqual(errors,[]);
   return;
 }
 if(process.env.PLAYBACK_AUDIO_TEST){
   await require("./test_playback_audio.cjs")({page,click,folder,first,work});
   assert.deepEqual(errors,[]);
   return;
 }
 if(healthTest){
   await require("./test_health.cjs")({page,click,shot,api,folder,run,depart:()=>{departed=true},disconnect:on=>{
     disconnected=on;
     if(on)for(const socket of feeds)socket.destroy();
   }});
   assert.deepEqual(errors,[]);
   return;
 }
 if(process.env.PREFERENCES_TEST){
   await require("./test_preferences.cjs")({page,click,shot,api,folder,first,work});
   assert.deepEqual(errors,[]);
   return;
 }
 // Resize the real loopback video through the desktop PiP layout. The live
 // MediaSource must survive both the animation and the return to the app.
 await page.waitForFunction(()=>img.currentTime>.35 && !img.paused && img.videoWidth>0);
 const live=await page.evaluate(()=>{
   const start={source:img.currentSrc,time:img.currentTime};
   window.desktopPip(true);
   return start;
 });
 for(const width of [456,445,436,420,409,403,400]){
   await page.setViewportSize({width,height:Math.round(width*9/16)});
   await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>resolve())));
   assert(await page.evaluate(source=>{
     const box=img.getBoundingClientRect();
     return img.currentSrc===source && !img.paused && !img.error &&
       box.width===innerWidth && box.height===innerHeight;
   },live.source),"The PiP picture should fill each frame without restarting");
 }
 await page.waitForFunction(t=>img.currentTime>t+.15,live.time);
 await page.evaluate(()=>window.desktopPip(false));
 await page.setViewportSize({width:1400,height:890});
 assert.equal(await page.evaluate(()=>img.currentSrc),live.source);
 console.log("Live PiP resize and return kept the same playing stream");
 console.log("monitor",(await api("/api/analytics")).monitors);
 await click("tabAI");
 await page.waitForSelector("#aiPane input");
 await page.waitForTimeout(1400);
 console.log("state",await api("/api/status"));
 await shot("ai");
 await page.locator('[aria-label="Virtual tripwire"]').click();
 await page.waitForSelector("#wireEditor");
 assert((await api("/api/analytics")).options.tripwire);
 await page.locator('[aria-label="Loitering"]').click();
 await page.waitForSelector('[aria-label="Wait (seconds)"]');
 await shot("wire");
 await click("listen");
 await page.waitForTimeout(800);
 await click("settingsBtn");
 await page.click('button[data-section="recording"]');
 await page.getByRole("button",{name:"HD",exact:true}).click();
 await page.waitForSelector('#hub .seg button[aria-pressed="true"]:enabled');
 assert.equal(cardQuality,2);
 console.log("HD quality sent",cardQuality);
 await page.click('button[data-section="app"]');
 await page.waitForSelector('#hub [aria-label="Share PC recordings"]');
 await page.locator('#hub [aria-label="Share PC recordings"]').click();
 await page.waitForTimeout(250);assert((await api("/api/analytics")).sharing);
 await page.locator('#hub [aria-label="Share PC recordings"]').click();
 await page.waitForTimeout(400);
 assert.equal(await page.getAttribute("#listen","aria-pressed"),"true");
 await page.keyboard.press("Escape");
 await page.waitForTimeout(300);
 await click("recBtn");await page.waitForFunction(()=>recording);await page.waitForTimeout(4400);await click("recBtn");await page.waitForFunction(()=>!recording);await page.waitForTimeout(400);
 const files=fs.readdirSync(folder).filter(n=>n.startsWith("rec_") && !n.includes(".part") && n.endsWith(".mp4"));assert(files.length);
 const streams=JSON.parse(execFileSync(probe,["-v","quiet","-of","json","-show_entries","stream=codec_name,duration",path.join(folder,files[0])],{windowsHide:true})).streams;
 console.log("recorded",streams);assert(streams.some(s=>s.codec_name===(pcm?"flac":"aac")));
 assert(Math.abs(+streams[0].duration-streams[1].duration)<.4);
 const decoded=execFileSync(ff,["-loglevel","error","-xerror","-i",path.join(folder,files[0]),"-map","0:a","-f","s16le","pipe:1"],{windowsHide:true});
 console.log("decoded audio",decoded.length);
 assert(decoded.length>20000 && decoded.some(n=>n>0));
 await click("rewind");await page.waitForTimeout(400);console.log("replay",await page.evaluate(()=>[window.replaying,img.currentTime,img.buffered.end(0)]));assert(await page.isVisible("#rewindBar"));await click("goLive");
 await page.click('a[href="#grid"]');await page.waitForSelector(".gridTile.on");await click("editGrid");
 const from=await page.locator(".gridTile").first().boundingBox(),to=await page.locator(".gridTile").last().boundingBox();
 await page.mouse.move(from.x+40,from.y+30);await page.mouse.down();await page.mouse.move(to.x+40,to.y+25,{steps:7});await page.mouse.up();
 assert(await page.evaluate(()=>JSON.parse(localStorage.getItem("tile-layouts")).wide.order.length===3));
 const grip=await page.locator(".sizeGrip").first().boundingBox();
 await page.mouse.move(grip.x+20,grip.y+18);await page.mouse.down();await page.mouse.move(grip.x+20,grip.y+140,{steps:6});await page.mouse.up();
 assert(await page.evaluate(()=>Object.values(JSON.parse(localStorage.getItem("tile-layouts")).wide.sizes).some(size=>size[1]===3)));
 await page.locator(".gridTile").first().press("Shift+ArrowRight");await page.locator(".gridTile").first().press("ArrowRight");await page.waitForTimeout(350);await shot("grid");
 console.log("grid",await page.evaluate(()=>localStorage.getItem("tile-layouts")));
 await page.click('a[href="#events"]');await page.selectOption("#eventKind",{label:"Tripwire"});await page.waitForSelector("#eventList .clip");await page.waitForTimeout(450);await shot("events");
 await page.fill("#eventPeople","3");assert.equal(await page.locator("#eventList .clip").count(),0);
 await page.fill("#eventPeople","2");assert.equal(await page.locator("#eventList .clip").count(),1);
 await page.click("#eventList .clip");await page.waitForSelector("#protectClip");await click("protectClip");await page.waitForTimeout(500);
 assert(fs.existsSync(path.join(folder,first.replace(".mp4",".keep"))));
 await page.selectOption("#timeZoom","900");await page.waitForTimeout(400);await shot("playback");
 await page.click(".lane button");
 await page.waitForTimeout(250);
 assert(await page.evaluate(()=>document.querySelector("#player").currentTime>=0));
 await page.click("#clipList .clipRow");
 await page.waitForFunction(file=>{
    const video=document.querySelector("#player");
    return video.currentSrc.includes(file) && video.readyState>=2 && Number.isFinite(video.duration) && video.currentTime>.4;
 },files[0]);
 console.log("playback",await page.evaluate(()=>[document.querySelector("#player").duration,document.querySelector("#player").webkitAudioDecodedByteCount]));
 await page.locator("#clipList .clipRow").last().click();
 await page.setViewportSize({width:390,height:844});await shot("mobile");await page.click('a[href="#live"]');await page.waitForTimeout(1000);await shot("phone");
 console.log("overflow",await page.evaluate(()=>[document.documentElement.scrollWidth,innerWidth]));
 await page.click("#ptzLink");
 await page.waitForSelector("#sideTabs");
 await page.click("#tabAI");
 await page.waitForSelector("#aiPane input");
 await page.locator("#aiPane").scrollIntoViewIfNeeded();
 await shot("phoneai");
 await api("/api/analytics",{id:"main",options:{}});
 await api("/api/motion",{on:false});
 let motionFile;
 for(let attempt=0;attempt<60;attempt++){
   const state=await api("/api/status");
   const data=await api("/api/clips");
   motionFile=data.clips.find(c=>c.motion && c.name!==first && c.seconds>0)?.name;
   if(motionFile && !state.motion.saving && fs.existsSync(path.join(folder,"thumbs",motionFile+".jpg")))break;
   await page.waitForTimeout(150);
 }
 assert(motionFile,"A finished motion clip should appear in the library");
 const thumb=fs.readFileSync(path.join(folder,"thumbs",motionFile+".jpg"));
 assert(thumb[0]===255 && thumb[1]===216 && thumb.length>1024);
 console.log("thumbnail",thumb.length);
 const info=JSON.parse(execFileSync(probe,["-v","quiet","-of","json","-show_entries","stream=codec_name,duration",path.join(folder,motionFile)],{windowsHide:true}));
 console.log("motion",info.streams);
 assert(info.streams.length===2);
 assert.deepEqual(errors,[]);
 console.log("success");
})().catch(e=>{console.error(e);process.exitCode=1}).finally(async()=>{await browser?.close();engine?.kill();server.close();setTimeout(()=>process.exit(process.exitCode||0),250)});
