// Browser coverage for the signed-out UI, automatic backup settings, queue
// and cloud playback. All Google API traffic is replaced with local fixtures.
const assert=require("node:assert/strict"),path=require("path");
module.exports=async({page,click,folder,first,work,api,shot})=>{
  const status=await api("/api/drive/status");
  assert(!status.connected && !status.policy.auto && !status.count);
  assert((await page.request.post(new URL("/api/drive/queue",page.url()).href,{data:{name:first}})).status()>=400);
  // The sign-in screen for each kind of build. Nothing here reaches Google.
  let screen={...status,configured:true},connects=[];
  await page.route("**/api/drive/*",r=>{
    const action=r.request().url().split("/").pop();
    if(action==="connect")connects.push(r.request().postDataJSON());
    else if(action!=="status")return r.continue();
    return r.fulfill({json:action==="status"?screen:{}});
  });
  const signIn=async()=>{
    await click("settingsBtn");
    await page.locator('#hubNav [data-section=backup]').click();
    await page.waitForSelector("#driveConnect");
  };
  await signIn();
  assert(await page.isVisible("#driveReady") && await page.isHidden("#driveDesktop") && await page.isHidden("#driveAndroid"));
  await shot("built-in");
  await click("driveConnect");
  for(let i=0;i<20 && !connects.length;i++)await page.waitForTimeout(50);
  assert.deepEqual(connects,[{}]);
  await click("closeHub");
  screen={...status,configured:false,android:true};
  await signIn();
  assert(await page.isVisible("#driveReady") && await page.isHidden("#driveDesktop") && await page.isHidden("#driveAndroid"));
  const failed={error:"Google sign-in was cancelled or is unavailable.",authFailed:true};
  screen={...screen,...failed};
  await page.waitForSelector("#driveSignature");
  // The same details help when a connected account cannot sign in again, but not when an upload fails.
  screen={...status,android:true,connected:true,email:"drive@example.com",error:"Google Drive is full. Free space and retry."};
  await page.waitForFunction(()=>document.querySelector(".driveError").textContent.includes("full"));
  assert(await page.isHidden("#driveAndroid"));
  screen={...screen,...failed};
  await page.waitForSelector("#driveSignature");
  await shot("android-sign-in-again");
  await click("closeHub");
  // The rest starts from a build without its own client.
  screen={...status,configured:false};
  await page.evaluate(()=>location.hash="#playback");
  await page.click('#clipSource [value=drive]');
  await page.click(".driveEmpty button");
  await page.waitForSelector("#driveClient");
  await shot("setup");
  await page.locator("#driveClient").setInputFiles({name:"not-a-client.json",mimeType:"application/json",buffer:Buffer.from("{}")});
  await click("driveConnect");
  await page.waitForSelector("#backup .driveError");
  assert.equal(connects.length,1);
  await click("closeHub");
  await page.unroute("**/api/drive/*");
  const requests=[];
  const state={...status,connected:true,email:"drive@example.com",count:3,bytes:347000000,
    limit:15000000000,usage:4200000000,last:Math.floor(Date.now()/1000)-170,
    status:"Backing up",current:{name:first,offset:5120000,size:9800000},policy:{...status.policy,auto:true}};
  await page.route("**/api/drive/*",async r=>{
    const action=r.request().url().split("/").pop(),body=r.request().postDataJSON();
    if(action==="status")return r.fulfill({json:state});
    if(action==="clips")return r.fulfill({json:{clips:[{name:first,drive:"test-id",motion:true,seconds:4,size:450000,tags:["Person"],camera:"Driveway"}]}});
    requests.push({action,body});
    if(action==="policy")state.policy=body;
    if(action==="pause")state.paused=body.paused;
    return r.fulfill({json:{ok:true}});
  });
  await click("settingsBtn");
  await page.locator('#hubNav [data-section=backup]').click();
  await page.waitForSelector("#backupPause");
  for(const width of [1440,768,390,320]){
    await page.setViewportSize({width,height:900});
    await page.evaluate(()=>document.querySelector("#hubPane").scrollTop=0);
    await shot("cloud-"+width);
    assert(await page.evaluate(()=>{const p=document.querySelector("#hubPane");return p.scrollWidth<=p.clientWidth+1}),"Settings overflow at "+width);
  }
  // Disconnecting warns only when the old project's backups would drop out of the list.
  for(const own of [false,true]){
    state.otherProject=own;
    await page.waitForResponse(r=>r.url().endsWith("/api/drive/status"));
    await page.waitForResponse(r=>r.url().endsWith("/api/drive/status"));
    let question="";
    page.once("dialog",d=>{question=d.message();d.dismiss()});
    await click("backupOff");
    assert(question.startsWith("Forget this Google account"));
    assert.equal(question.includes("Playback → Drive"),own);
  }
  assert(!requests.some(r=>r.action==="disconnect"));
  await click("backupPause");
  await page.waitForFunction(()=>document.querySelector("#backupPause").textContent==="Resume");
  await click("backupPause");
  await page.locator("#backup [name=people]").check();
  await page.locator("#backup [name=kbps]").fill("128");
  await page.locator("#backup [name=start]").selectOption("22");
  await page.locator("#backup [name=end]").selectOption("6");
  await page.locator("#backup [type=submit]").click();
  await page.waitForResponse(r=>r.url().endsWith("/api/drive/status"),{timeout:5000});
  assert(state.policy.people && state.policy.kbps===128 && state.policy.start===22 && state.policy.end===6);
  await click("closeHub");
  await page.setViewportSize({width:1440,height:900});
  await page.click('#clipSource [value=device]');
  await page.locator('.clipRow').first().click();
  await page.waitForSelector("#driveClip");
  await click("driveClip");await click("driveDirect");
  await page.waitForSelector("#driveDialog",{state:"hidden"});
  assert.deepEqual(requests.at(-1),{action:"queue",body:{name:first}});
  await page.route("**/api/clip?drive=*",r=>r.fulfill({path:path.join(folder,first),contentType:"video/mp4"}));
  await page.click('#clipSource [value=drive]');
  await page.locator(".clipRow").first().click();
  await page.waitForFunction(()=>{const v=document.querySelector("#player");return v.currentSrc.includes("drive=test-id") && v.currentTime>0.1 && !v.paused});
  assert((await page.getAttribute("#downloadClip","href")).endsWith("?drive=test-id"));
  assert(await page.isHidden("#protectClip") && await page.isHidden("#driveClip"));
  await shot("cloud-player");
  console.log("Direct Drive setup, pause, settings, mobile layouts, queue selection, playback and download passed.");
};
