// Test the native PiP bridges without changing a real app's settings.
const {chromium}=require("./target/browser/node_modules/playwright-core");
const fs=require("node:fs"),assert=require("node:assert/strict");
async function check(browser,phone){
  const page=await browser.newPage({viewport:phone?{width:390,height:844}:{width:1280,height:800}});
  const errors=[];
  page.on("pageerror",err=>errors.push(err.message));
  page.setDefaultTimeout(5000);
  const enabled={pip_on_minimize:false,pip_on_cover:false};
  await page.addInitScript(phone=>{
    window.signals=[];
    const send=value=>window.signals.push(value);
    if(phone)window.phone={
      canPip:()=>true,autoPip:()=>!!window.floatEnabled,
      setAutoPip:on=>window.floatEnabled=on,
      pipAvailable:ready=>send(ready?"pip-watch":"pip-pause"),
      pipSource:(...bounds)=>window.sourceBounds=bounds,
      pip:()=>send("pip-on")
    };
    else window.ipc={postMessage:send};
  },phone);
  await page.route("**/*",r=>{
    const url=new URL(r.request().url()),p=url.pathname;
    if(url.hostname!=="127.0.0.1")return r.abort();
    if(p==="/")return r.fulfill({contentType:"text/html",body:fs.readFileSync("ui/index.html","utf8").replaceAll("{{local_volume}}","65").replaceAll("{{version}}","1.0.0")});
    if(/^\/[a-z]+\.(css|js)$/.test(p))return r.fulfill({path:"ui"+p});
    if(p==="/api/app"){
      if(r.request().method()==="POST")Object.assign(enabled,r.request().postDataJSON());
      return r.fulfill({json:{background:phone?null:{...enabled,keep_running:true,start_with_windows:true}}});
    }
    if(p==="/api/live")return r.abort();
    const data={
      status:{camera:{id:"main",name:"Gate"},configured:true,controls:{},video:"Connecting",motion:{},server:"local"},
      clips:{clips:[]},analytics:{options:{},monitors:[]},health:{cameras:[]},storage:{available:true,free:1e10}
    };
    return r.fulfill({json:data[p.slice(5)]||{}});
  });
  const wait=expected=>page.waitForFunction(value=>window.signals.at(-1)===value,expected);
  await page.goto("http://127.0.0.1/",{waitUntil:"domcontentloaded"});
  await wait("pip-watch");
  await page.waitForFunction(()=>configured);
  if(phone){
    await page.waitForFunction(()=>window.sourceBounds?.length===4);
    const checkSource=async()=>{
      const [l,t,r,b]=await page.evaluate(()=>window.sourceBounds);
      const {width,height}=page.viewportSize();
      assert(l>=0 && t>=0 && r>l && b>t && r<=1 && b<=1);
      assert(Math.abs((r-l)*width/((b-t)*height)-16/9)<.02);
      return [l,t,r,b];
    };
    const portrait=await checkSource();
    await page.setViewportSize({width:844,height:390});
    await page.waitForFunction(old=>JSON.stringify(window.sourceBounds)!==JSON.stringify(old),portrait);
    await checkSource();
    await page.setViewportSize({width:390,height:844});
    await page.waitForFunction(old=>JSON.stringify(window.sourceBounds)===JSON.stringify(old),portrait);
  }
  const both=phone?["Automatic picture-in-picture"]:["Picture-in-picture when minimized","Picture-in-picture when covered"];
  for(const name of both)for(const on of [true,false]){
    await page.click("#settingsBtn");await wait("pip-pause");
    await page.click('[data-section="app"]');
    const input=page.getByRole("switch",{name,exact:true});
    assert.equal(await input.isChecked(),!on);
    await input.click();
    if(phone)await page.waitForFunction(on=>window.floatEnabled===on,on);
    else await page.waitForFunction(name=>!document.querySelector('[aria-label="'+name+'"]').disabled,name);
    if(phone)assert.equal(await page.evaluate(()=>window.floatEnabled),on);
    else assert.deepEqual([enabled.pip_on_minimize,enabled.pip_on_cover],both.map(n=>n===name&&on));
    await page.click("#closeHub");await wait("pip-watch");
  }
  await page.click('a[href="#health"]');await wait("pip-pause");
  await page.click('a[href="#live"]');await wait("pip-watch");
  assert.equal(await page.evaluate(()=>{
    window.replaying=true;
    document.dispatchEvent(new Event("replay"));
    return window.signals.at(-1);
  }),"pip-pause");
  await page.evaluate(()=>window.endReplay());await wait("pip-watch");
  await page.click("#pipBtn");await wait("pip-on");
  assert(await page.evaluate(()=>document.body.classList.contains("pip")));
  if(phone){
    const bounds=await page.evaluate(()=>window.sourceBounds);
    await page.setViewportSize({width:360,height:203});
    await page.waitForTimeout(180);
    assert.deepEqual(await page.evaluate(()=>window.sourceBounds),bounds);
    await page.evaluate(()=>window.phonePip(false));
  }
  else {await page.keyboard.press("Escape");await wait("pip-off")}
  assert(!await page.evaluate(()=>document.body.classList.contains("pip")));
  assert.deepEqual(errors,[]);
  await page.close();
  console.log((phone?"Android":"Windows")+" bridge, option, page guards and manual PiP passed.");
}
(async()=>{
  const browser=await chromium.launch({executablePath:process.env.CHROME||"C:/Program Files/Google/Chrome/Application/chrome.exe",headless:true});
  try{await check(browser,false);await check(browser,true)}
  finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
