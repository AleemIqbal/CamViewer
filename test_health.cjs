// Run HEALTH_TEST=1 node test_features.cjs against the three loopback cameras.
const assert=require("assert"),fs=require("fs"),path=require("path");
module.exports=async ({page,click,shot,api,folder,run,depart,disconnect})=>{
  async function until(endpoint,test){
    let state;
    for(let attempt=0;attempt<110;attempt++){
      state=await api(endpoint);
      if(test(state))return state;
      await page.waitForTimeout(200);
    }
    assert.fail("Timed out at "+endpoint+" ("+(state.parking||state.motion?.error||"no event")+")");
  }
  await page.waitForFunction(()=>hasFrame);
  await click("tabAI");
  const toggle=label=>page.getByRole("switch",{name:label,exact:true}).click();
  await toggle("Person & animal labels");
  await page.waitForFunction(()=>motion.labels);
  assert((await api("/api/analytics")).options.labels);
  assert(!(await api("/api/analytics")).options.animals);
  // Supply known positions to test label rendering independently from inference.
  await page.route("**/api/people",r=>r.fulfill({json:{people:[[1,[.15,.2,.35,.8]]],animals:[[.64,.5,.9,.9]]}}));
  await page.waitForSelector("#subjectNames .animal");
  assert.deepEqual(await page.locator("#subjectNames span").allTextContents(),["Person","Animal"]);
  await shot("labels");
  await toggle("Activity heatmap");
  await page.waitForSelector("#thermal:not([hidden])");
  await page.waitForFunction(()=>document.querySelector("#heatStatus")?.textContent.includes("Waiting"));
  await toggle("Motorcycle & car theft detection");
  await page.waitForSelector("#zoneEditor");
  await page.locator("#zoneEditor").scrollIntoViewIfNeeded();
  await page.waitForFunction(()=>document.querySelector("#parkingStatus").textContent.includes("Waiting for car"));
  const zone=await page.locator("#zoneEditor").boundingBox();
  await page.mouse.move(zone.x+zone.width*.5,zone.y+zone.height*.5);
  await page.mouse.down();await page.mouse.move(zone.x+zone.width*.6,zone.y+zone.height*.5);await page.mouse.up();
  await until("/api/analytics",s=>s.options.zone[0]>.25);
  await page.locator('[aria-label="Missing for (seconds)"]').fill("4");
  await page.locator('[aria-label="Missing for (seconds)"]').press("Tab");
  await until("/api/analytics",s=>s.options.missing===4);
  await until("/api/analytics",s=>s.parking.includes("Waiting for car"));
  await page.waitForFunction(()=>document.querySelector("#parkingStatus").textContent.includes("Waiting for car"));
  await page.getByRole("button",{name:"Save parked view"}).click();
  await page.waitForSelector('#parkingStatus.armed',{timeout:22000});
  assert.equal((await api("/api/analytics")).options.parked_view.length,192);
  await shot("parking");
  const sample=data=>data.cameras.find(c=>c.active).stream;
  const checks=await until("/api/health?range=1h",d=>{
    const s=sample(d);
    return s.image?.reference && s.display>0 && s.latency!=null && s.loss!=null && d.history?.summary?.fps>0;
  });
  const measured=sample(checks);
  assert(measured.delay>=0 && measured.dropped>=0 && measured.fps>0);
  assert.equal(measured.loss,0);
  assert(measured.score<=100 && measured.score>=0);
  assert(measured.days>0);
  assert(measured.image.saved);
  assert.equal(checks.history.points.length,60);
  assert(!JSON.stringify(checks).includes('"pixels"'));
  await api("/api/health/reference",{id:checks.history.id});
  for(const [range,n] of [["24h",96],["7d",168],["30d",120]]){
    const report=await api("/api/health?range="+range);
    assert.equal(report.history.points.length,n);
    assert(report.history.summary.uptime>0);
  }
  console.log("Measured FPS, renderer, RTSP, recording forecast, reference and all history ranges passed.");
  if(process.env.HEALTH_PREVIEW){
    // Give the simulated cameras time to fill the chart for the README.
    await page.click('a[href="#health"]');
    for(let n=0;n<70;n++){
      const {cameras}=await api("/api/health");
      if(cameras.find(c=>c.active).stream.bits.every(v=>v>0))break;
      await page.waitForTimeout(1000);
    }
    await click("healthRefresh");
    await page.waitForTimeout(500);
    await shot("health-preview");
    await page.click('a[href="#live"]');
  }
  depart();
  await until("/api/status",s=>s.motion.saving);
  const recorded=await until("/api/health",d=>sample(d).written>0 && sample(d).image.flags.includes("blocked"));
  assert(sample(recorded).issues.includes("blocked"));
  console.log("Recording frame rate and simulated camera obstruction passed.");
  assert(!(await api("/api/status")).motion.siren);
  await page.click('a[href="#health"]');
  await page.waitForSelector('#healthRows [data-state="Live"]');
  const {cameras}=await api("/api/health");
  assert.equal(cameras.length,3);
  assert.equal(cameras.filter(c=>c.stream?.state==="Live").length,2);
  assert.equal(cameras.filter(c=>c.stream===null).length,1);
  assert(cameras.find(c=>c.active).stream.bits.some(n=>n>0));
  assert(!JSON.stringify(cameras).includes("rtsp://"));
  await page.waitForFunction(()=>document.querySelector("#healthFree").textContent!=="—");
  await page.waitForSelector('#imageChecks [data-status="attention"]');
  assert.equal(await page.locator("#healthMetrics button").count(),12);
  await page.click('#historyRange [value="7d"]');
  await page.waitForFunction(()=>document.querySelector("#historyReadout").textContent.includes("7d"));
  await page.selectOption("#historyMetric","latency");
  await shot("health");
  await page.selectOption("#healthFilter","idle");
  assert.equal(await page.locator("#healthRows .healthLine").count(),1);
  await page.selectOption("#healthFilter","all");
  for(const width of [1024,768,360,390]){
    await page.setViewportSize({width,height:844});
    assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
    await shot("health"+width);
  }
  await page.getByRole("button",{name:"Open Gate in Live"}).click();
  await page.waitForSelector("#img");
  await until("/api/status",s=>s.motion.saved>0 && !s.motion.saving);
  const events=(await api("/api/clips")).clips.filter(c=>c.tags?.includes("Possible theft"));
  assert.equal(events.length,1);
  assert(events[0].protected && events[0].seconds>10);
  assert(fs.statSync(path.join(folder,events[0].name)).size>0);
  run(["-xerror","-i",path.join(folder,events[0].name),"-map","0:v","-f","null","-"]);
  console.log("Protected event decoded",events[0].seconds,"seconds");
  await page.click('a[href="#events"]');
  await page.selectOption("#eventKind",{label:"Possible theft"});
  await page.waitForSelector("#eventList .clip");
  await page.click('a[href="#health"]');
  disconnect(true);
  await until("/api/health",s=>s.cameras.filter(c=>c.stream?.lost!=null && c.stream.state==="Offline").length===2);
  await until("/api/health?range=1h",d=>d.history.summary?.drops>=1);
  await page.selectOption("#healthFilter","issues");
  await click("healthRefresh");
  await page.waitForSelector('#healthRows [data-state="Offline"]');
  await shot("disconnected");
  disconnect(false);
  await until("/api/health",s=>s.cameras.filter(c=>c.stream?.lost!=null && c.stream.state==="Live").length===2);
  assert.equal((await api("/api/clips")).clips.filter(c=>c.tags?.includes("Possible theft")).length,1);
  console.log("Lost streams and automatic recovery passed.");
  console.log("Health, filtering, responsive layouts, live labels, heatmap, parking zone and event search passed.");
};
