// Exercise the dashboard with deterministic history, including missing samples.
// Only a Playwright test page receives these readings.
const {chromium}=require("./target/browser/node_modules/playwright-core");
const fs=require("node:fs"),assert=require("node:assert/strict");
const stream={state:"Live",format:"1280 × 720 · H.264",fps:19.9,display:19.3,display_age:3,written:19.4,latency:18,loss:0.2,
  dropped:0.5,delay:280,ai:78,ai_age:8,days:9.2,bitrate:830000,uptime:86634,lost:8411,score:95,issues:["ai"],
  recording:true,parking:"Armed · Motorcycle parked",image:{samples:40,age:1,light:103,glare:3,comparable:true,reference:true,saved:true,flags:[],alignment:"aligned"},
  bits:Array.from({length:60},(_,i)=>825000+42000*Math.sin(i)+Math.cos(i/4)*70000)};
const camera={name:"Driveway",id:"main",active:true,stream};
const cameras=[camera,{id:"porch",name:"Porch",stream:null}];
function history(range,id){
  const [step,count]=({"1h":[60,60],"24h":[900,96],"7d":[3600,168],"30d":[21600,120]})[range];
  const summary={uptime:99.92,gaps:1,fps:19.7,display:19.3,written:19.1};
  const points=Array.from({length:count},(_,i)=>{
    if(id==="porch" || i===32)return null;
    const fps=19.5+Math.sin(i)*.3+Math.cos(i*.38)*.6-(i===15?6:0);
    return {fps,display:fps-.5-Math.abs(Math.cos(i*.7)*1.1),written:i%9<6?fps-1.7-Math.sin(i*.9)*.55:null,loss:0.2,latency:15+(i%11),uptime:100,days:9};
  });
  return {id,first:Math.floor(Date.now()/1000)-step*(count-1),step,summary:id==="porch"?null:summary,points};
}
(async()=>{
  const browser=await chromium.launch({executablePath:process.env.CHROME||"C:/Program Files/Google/Chrome/Application/chrome.exe",headless:true});
  try{
    const page=await browser.newPage({viewport:{width:1440,height:1024}});
    const errors=[];page.on("pageerror",err=>errors.push(err.message));page.setDefaultTimeout(7000);
    await page.route("**/*",r=>{
      const u=new URL(r.request().url()),p=u.pathname;
      if(u.hostname!=="127.0.0.1")return r.abort();
      if(p==="/")return r.fulfill({contentType:"text/html",body:fs.readFileSync("ui/index.html","utf8").replaceAll("{{local_volume}}","65").replaceAll("{{version}}",fs.readFileSync("Cargo.toml","utf8").match(/^version = "([^"]+)"/m)[1])});
      if(/^\/[a-z]+\.(css|js)$/.test(p))return r.fulfill({path:"ui"+p});
      if(p==="/api/live")return r.abort();
      const data={status:{camera:{id:"main",name:"Driveway"},configured:true,controls:{},video:"Live",motion:{},server:"local"},
        clips:{clips:[]},analytics:{options:{},monitors:[]},health:{cameras,free:82500000000,available:true,
        history:history(u.searchParams.get("range")||"1h",u.searchParams.get("camera")||"main")}};
      return r.fulfill({json:data[p.slice(5)]||{}});
    });
    stream.ai=540;
    await page.goto("http://127.0.0.1/#health",{waitUntil:"domcontentloaded"});
    await page.waitForSelector("#healthDetail:not([hidden])");
    assert.equal(await page.locator(".healthMetric").count(),12);
    assert.equal(await page.locator("#scoreNumber").textContent(),"95");
    assert.equal(await page.locator("#imageChecks span").count(),7);
    assert.match(await page.textContent("#diagnoses"),/Slow AI/);
    for(const width of [1440,1081,1024,768,390,320]){
      await page.setViewportSize({width,height:width>720?1024:850});
      await page.waitForTimeout(160);
      await page.screenshot({path:"target/diagnostics-"+width+".png"});
      assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth && document.querySelector("#healthPage").scrollWidth<=document.querySelector("#healthPage").clientWidth+1),"Width "+width);
    }
    for(const r of ["24h","7d","30d","1h"]){
      await page.click('#historyRange button[value="'+r+'"]');
      await page.waitForFunction(r=>document.querySelector("#historyReadout").textContent.includes("· "+r),r);
    }
    await page.click('[data-metric="latency"]');
    assert.equal(await page.inputValue("#historyMetric"),"latency");
    await page.locator("#historyPlot").press("ArrowLeft");
    assert.match(await page.textContent("#historyReadout"),/ms/);
    await page.selectOption("#healthCamera","porch");await page.waitForFunction(()=>document.querySelector("#scoreGrade").textContent==="Idle");
    stream.issues=["reconnect","display","written","fps","delay","moved"];
    stream.image.alignment="moved";stream.image.flags=["moved"];
    stream.score=28;
    await page.selectOption("#healthCamera","main");
    await page.waitForFunction(()=>document.querySelector("#alignmentHint").textContent.includes("paused"));
    assert.equal(await page.locator("#diagnoses div").count(),7);
    await page.click("#referenceSave");await page.click("#cancelReference");
    assert(await page.isHidden("#referencePrompt"));
    assert.deepEqual(errors,[]);
    console.log("Score, metrics, diagnostics, image checks, history ranges, keyboard, camera switching and six viewport widths passed.");
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
