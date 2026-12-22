const assert = require("node:assert/strict"), fs = require("node:fs"), vm = require("node:vm");
const ui = file => fs.readFileSync(__dirname+"/ui/"+file,"utf8");
const html = ui("index.html"), js = ui("camera.js");
const nodes = {};
function $(id) {
  assert(html.includes('id="'+id.slice(1)+'"'),id);
  return nodes[id] ??= {setAttribute(k,v){this[k]=v},addEventListener(){}};
}
const img={readyState:4,videoWidth:1280,videoHeight:720,currentTime:0};
const writes=[], notices=[];
let steps=0,busy=false,step=()=>{};
const ctx = vm.createContext({
  $, img, live:true, hasFrame:true, current:{id:"main"},
  cam:{positions:{pos_mark_details:[0]}},
  document:{querySelectorAll:()=>[],addEventListener(){}},
  el:()=>({
    getContext:()=>({drawImage(){},getImageData:()=>({data:new Uint8Array(64*36*4).fill(busy && steps%2 ? 255 : 0)})}),
    toDataURL:()=>"data:image/jpeg;base64,AA=="
  }),
  setTimeout(fn,ms){steps++;img.currentTime+=ms/1000;step();fn()},
  quick(){},toast(text){notices.push(text)},
  async call(action,body){writes.push([action,body]);return {pictures:{"0":123}}}
});
const run = source=>vm.runInContext(source,ctx);
run(js.slice(js.indexOf("const spots ="),js.indexOf("function positionTiles()")));
run(html.slice(html.indexOf("const rates ="),html.indexOf("function reconnect()")));
(async()=>{
  await run("capturePosition(0,watching,false)");
  assert.equal(writes.length,1);
  assert.equal(writes[0][1].camera,"main");
  assert.equal(run("pictureAddress(0)"),"/api/position-picture?id=0&camera=main&v=123");
  await run("capturePosition(0,watching,true)");
  assert.equal(steps,7);
  busy=true;steps=0;
  await run("capturePosition(0,watching,true)");
  assert.equal(steps,20);
  assert.equal(writes.length,3);
  steps=0;step=()=>{if(steps===2)run("cancelPicture()")};
  await run("capturePosition(0,watching,true)");
  assert.equal(writes.length,3);
  step=()=>{};img.readyState=0;
  await run("capturePosition(0,watching,false)");
  assert.equal(writes.length,3);
  assert.equal(notices.length,1);
  img.readyState=4;
  for(let i=0;i<15;i++)run("updateFps({fps:20.2})");
  assert.equal($("#fpsValue").textContent,"20.2");
  assert.equal($("#fpsGraph").d.match(/M/g).length,10);
  run("updateFps(null)");
  assert.equal($("#stats").hidden,true);
  assert.equal(run("rates.length"),0);
  console.log("Position save, stable and busy scenes, cancellation, missing video and FPS tests passed");
})().catch(error=>{console.error(error);process.exitCode=1});
