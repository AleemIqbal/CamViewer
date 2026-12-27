const assert=require("node:assert/strict"),vm=require("node:vm"),fs=require("node:fs");
const read=file=>fs.readFileSync(__dirname+"/ui/"+file,"utf8");
const html=read("index.html");
new Function(html.split("<script>")[1].split("</script>")[0]);
for(const sampleRate of [8000,16000,44100,48000,96000]){
 let Worklet,frames=[];
 vm.runInNewContext(read("mic.js"),{sampleRate,AudioWorkletProcessor:class {},registerProcessor:(n,c)=>Worklet=c});
 const worklet=new Worklet();
 worklet.port={postMessage:d=>frames.push(d)};
 for(let i=0;i<sampleRate*2;i+=128)worklet.process([[new Float32Array(Math.min(128,sampleRate*2-i)).fill(.5)]]);
 assert.equal(frames.length,25);
 assert(frames.every(frame=>frame.byteLength===1280 && frame.every(x=>x===16384)));
}
console.log("Worklet rates passed");
const noop=()=>{},nodes={},calls=[];
function $(id){
 assert(html.includes('id="'+id.slice(1)+'"'),id);
 const label={textContent:id};
 return nodes[id]??={value:65,addEventListener:noop,setAttribute:noop,showModal(){this.open=true},close(){this.open=false},querySelector:()=>id==="#checkAudio"?null:label};
}
let failure,worklet,stopped=false;
const track={stop(){stopped=true}};
const ctx={$,clearTimeout,setTimeout,clearInterval,setInterval,AbortController,URL,window:{isSecureContext:true,addEventListener:noop},document:{addEventListener:noop},navigator:{mediaDevices:{getUserMedia:async()=>{calls.push("mic");return {getAudioTracks:()=>[track],getTracks:()=>[track]}}}},
 AudioContext:class{audioWorklet={addModule:noop};resume(){} async close(){} createMediaStreamSource(){return {connect:noop}}},
 AudioWorkletNode:class{port={};constructor(){worklet=this}connect(){}},
 fetch:async(path,opts)=>{
 const action=path.split("/").pop();calls.push(action);
 if(action==="send")assert.equal(opts.body.byteLength,1280);
 return {ok:!failure,blob:async()=>new Blob(),json:async()=>failure||{codec:"PCMA",token:"session"}};
 }};
let now=0,pulse;
ctx.Date={now:()=>now};
ctx.setInterval=(fn,ms)=>{assert.equal(ms,80);pulse=fn;return 1};
ctx.clearInterval=()=>{pulse=null};
vm.runInNewContext(read('intercom.js'),ctx);
(async()=>{
 await $("#checkAudio").onclick();
 assert.deepEqual(calls.splice(0),["check"]);
 assert(!html.includes("confirmSiren"));
 await $("#alarm").onclick();await $("#alarm").onclick();
 assert.deepEqual(calls.splice(0),["start","send","stop"]);
 assert.equal(pulse,null);
 await $("#alarm").onclick();
 for(now=80;now<=30000;now+=80){pulse();await new Promise(resolve=>setImmediate(resolve))}
 assert.equal(calls.filter(x=>x==="send").length,375);
 assert.equal(calls.at(-1),"stop");
 assert.equal(pulse,null);
 assert.equal($("#sirenLeft").hidden,true);
 calls.length=0;
 const saved=[],errors=[];
 let finish;
 ctx.toast=msg=>errors.push(msg);
 ctx.api=async(path,body,keepalive)=>{
   assert.equal(path,"/api/local-volume");assert.equal(keepalive,true);
   saved.push(body.value);
   if(saved.length===1) await new Promise(resolve=>finish=resolve);
 };
 $("#volume").value="43";$("#volume").oninput();
 assert.equal($("#volumeValue").textContent,"43%");
 const firstSave=$("#volume").onchange();
 for(const value of ["100","0"]){
   $("#volume").value=value;$("#volume").oninput();await $("#volume").onchange();
 }
 assert.deepEqual(saved,[43]);
 finish();await firstSave;
 assert.deepEqual(saved,[43,0]);
 assert.equal($("#volumeValue").textContent,"0%");
 assert.deepEqual(errors,[]);
 ctx.api=async()=>{throw Error("Disk full")};
 $("#volume").value="7";$("#volume").oninput();await $("#volume").onchange();
 assert.match(errors[0],/save local volume/);
 console.log("Queued volume changes, mute and save failure passed");
 await $("#speak").onclick();worklet.port.onmessage({data:new Int16Array(640)});await $("#speak").onclick();
 assert.deepEqual(calls.splice(0),["check","mic.js","mic","start","send","stop"]);
 assert(stopped);
 failure={error:"Selected stream: no speaker track. Alternate stream: no speaker track. ONVIF profile lookup failed."};
 await $("#speak").onclick();assert.deepEqual(calls.splice(0),["check"]);assert.equal($("#audioSettings").hidden,false);
 failure={error:"Selected stream: no speaker track. ONVIF 1: no speaker track. ONVIF 2: no speaker track."};
 await $("#checkAudio").onclick();
 assert.match($("#audioStatus").textContent,/ONVIF connected.*3 streams/);
 assert.equal($("#audioSettings").hidden,true);
 console.log("Silent check, camera alarm, microphone, cleanup and missing tracks passed");
})();

