// PLAYBACK_AUDIO_TEST=1 node test_features.cjs. Play the generated AAC clip
// in the temporary profile and check actual media state as well as the UI.
const assert=require("node:assert/strict"),fs=require("fs"),path=require("path");
module.exports=async({page,click,folder,first,work})=>{
  const second="rec_2026-12-24_09-13-15_000002.mp4";
  fs.copyFileSync(path.join(folder,first),path.join(folder,second));
  const slider=page.getByRole("slider",{name:"Playback volume"});
  const check=async (value,muted=false)=>{
    await page.waitForFunction(([v,m])=>{
      const p=document.querySelector("#player");
      return p.muted===m && (m || Math.abs(p.volume*100-v)<.01) &&
        document.querySelector("#playbackLevel").textContent===v+"%";
    },[value,muted]);
    assert.equal(await slider.inputValue(),String(value));
    assert.equal(await slider.getAttribute("aria-valuetext"),value+"%");
    assert.equal(await page.getAttribute("#playbackMute","aria-label"),muted?"Unmute playback":"Mute playback");
    assert.equal(await page.inputValue("#volume"),"65");
  };
  await page.click('a[href="#playback"]');
  await page.click('.clipRow[data-name="'+first+'"]');
  await page.waitForFunction(()=>document.querySelector("#player").currentTime>.1);
  assert(await page.locator("#player").evaluate(p=>p.webkitAudioDecodedByteCount>0));
  await check(100);
  await slider.press("PageDown");
  await slider.press("ArrowLeft");
  await check(89);
  await click("playbackMute");
  await check(0,true);
  await click("followTime");
  await page.locator("#player").evaluate(p=>p.currentTime=p.duration-.2);
  await page.waitForFunction(file=>document.querySelector("#player").currentSrc.includes(file),second);
  await check(0,true);
  await page.reload({waitUntil:"domcontentloaded"});
  await check(0,true);
  await click("playbackMute");
  await check(89);
  await slider.press("Home");
  await check(0,true);
  await click("playbackMute");
  await check(89);
  await click("playbackMute");
  await slider.press("ArrowRight");
  await check(1);
  await slider.press("End");
  await check(100);
  const box=await slider.boundingBox();
  await page.mouse.click(box.x+box.width/2,box.y+box.height/2);
  await check(50);
  await page.reload({waitUntil:"domcontentloaded"});
  await check(50);
  console.log("Playback audio, mute, zero, Auto-next, reload and independent live volume passed.");
  await page.waitForSelector("#protectClip");
  for(const width of [1920,1251,1081,721,720,390,320]){
    await page.setViewportSize({width,height:width>720?970:844});
    const bar=page.locator(".playerBar");
    await bar.screenshot({path:path.join(work,"audio-"+width+".png")});
    assert(await bar.evaluate(el=>el.scrollWidth<=el.clientWidth &&
      [...el.querySelectorAll("button,input,select,a,output")].filter(c=>!c.hidden).every(c=>{
        const r=c.getBoundingClientRect();
        return r.x>=0 && r.right<=innerWidth && r.width>0 && r.bottom<=el.getBoundingClientRect().bottom;
      })),"Controls should fit at "+width);
    if(width===390){await click("playbackMute");await check(0,true)}
  }
  console.log("Playback control layout passed from 320 to 1920 pixels.");
  const requests=[];
  await page.route("**/api/drive/export",r=>{
    requests.push(r.request().postDataJSON());
    return r.fulfill({json:{file:"test.mp4"}});
  });
  await click("driveClip");
  assert.match(await page.textContent("#driveInstructions"),/Drive for desktop/);
  await click("driveCancel");
  assert.equal(requests.length,0);
  await click("driveClip");await click("driveChoose");
  await page.waitForSelector("#driveClip:enabled");
  assert.deepEqual(requests,[{name:second,pc:false}]);
  // Simulate the other recording sources with the same local audio fixture.
  // No account, paired PC or SD card is needed.
  const card="card_main_1798103535000_0_4_1.mp4",cloud="cloud_1_0_20261224_091215_1.mp4";
  const data=(url,json)=>page.route("**/api/"+url,r=>r.fulfill({json}));
  await data("card/clips?*", {clips:[{name:card,seconds:4,kind:"Alarm"}]});
  await data("card/fetch",{});
  await data("v380",{signed_in:true,devices:[{id:1,name:"Gate"}]});
  await data("cloud/days?*",{days:["2026-12-24"]});
  await data("cloud/clips?*",{clips:[{name:cloud,seconds:4}]});
  await data("cloud/fetch",{});
  await data("pc/clips",{clips:[{name:first,seconds:4}]});
  await page.route("**/api/cloud/thumb?*",r=>r.abort());
  await page.route("**/api/clip?*",r=>r.fulfill({path:path.join(folder,first),contentType:"video/mp4"}));
  await page.setViewportSize({width:390,height:844});
  for(const name of [card,cloud,"pc:"+first]){
    await page.evaluate(n=>location.hash="#playback/"+encodeURIComponent(n),name);
    await page.waitForFunction(n=>{
      const p=document.querySelector("#player");
      return p.currentSrc.includes(n) && !p.paused && p.currentTime>.1;
    },name.replace(/^pc:/,""));
    await check(0,true);
    await click("driveClip");await click("driveChoose");
    await page.waitForSelector("#driveClip:enabled");
    assert.deepEqual(requests.at(-1),{name:name.replace(/^pc:/,""),pc:name.startsWith("pc:")});
    await click("playbackMute");
    await check(50);
    await click("playbackMute");
    await check(0,true);
  }
  await page.evaluate(()=>{window.phone={saveDrive:(name,pc)=>{window.exported=[name,pc];window.driveExportDone("cancelled")}}});
  await click("driveClip");
  assert.match(await page.textContent("#driveInstructions"),/file picker/);
  await click("driveChoose");
  assert.deepEqual(await page.evaluate(()=>window.exported),[first,true]);
  console.log("Google Drive export, cancellation, source selection and Android picker bridge passed.");
  assert(fs.readFileSync(path.join(folder,first)).equals(fs.readFileSync(path.join(folder,second))));
  console.log("SD, cloud and Home PC playback kept mute and restored volume. Clip bytes unchanged.");
};
