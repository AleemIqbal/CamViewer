// PREFERENCES_TEST=1 node test_features.cjs. An isolated profile, three
// simulated cameras, a browser-generated microphone and no physical sound.
const assert=require("node:assert/strict"),fs=require("fs"),path=require("path");
module.exports=async({page,click,shot,api,folder,first,work})=>{
 const btn=name=>page.getByRole("button",{name,exact:true});
 const open=section=>page.locator('#hubNav [data-section="'+section+'"]').click();
 const testDir=path.join(work,"Test drive");
 const custom=path.join(testDir,"CamViewer Recordings");
 fs.mkdirSync(testDir);
 await page.waitForFunction(()=>hasFrame);
 const slider=page.locator("#volume");
 assert.equal(await slider.inputValue(),"65");
 for(const [key,value] of [["Home",0],["End",100],["ArrowLeft",99]]){
   const write=page.waitForResponse(r=>r.url().endsWith("/api/local-volume") && r.request().method()==="POST");
   await slider.press(key);
   assert.equal((await write).status(),200);
   const config=JSON.parse(fs.readFileSync(path.join(work,"config.json")));
   assert.equal(config.local_volume,value);
   assert.equal(config.volume,undefined);
   assert.equal(config.local_audio,true);
   await page.reload({waitUntil:"domcontentloaded"});
   await page.waitForSelector("#volume");
   assert.equal(await slider.inputValue(),String(value));
   assert.equal(await page.locator("#volumeValue").textContent(),value+"%");
   assert.equal(await slider.evaluate(el=>el.style.getPropertyValue("--progress")),value+"%");
 }
 console.log("Local volume, including mute, restored after reload.");
 await page.waitForFunction(()=>hasFrame);
 await click("settingsBtn");await open("siren");
 await page.waitForSelector(".pickSound");
 assert.equal(await page.locator(".pickSound").count(),7);
 assert.equal((await api("/api/sirens")).selected,"camera");
 const warning="Urdu · موٹر سائیکلیں اور گاڑیاں";
 await btn("Preview "+warning+" on this device").click();
 await btn("Stop preview").click();
 assert.equal((await api("/api/sirens")).selected,"camera");
 await btn(warning).click();
 await page.waitForSelector('.pickSound[aria-label="'+warning+'"][aria-pressed="true"]');
 assert.equal((await api("/api/sirens")).selected,"vehicle-watch");
 assert.equal(await btn("Delete "+warning).count(),0);
 await btn("Rapid yelp").click();
 await page.waitForSelector('.pickSound[aria-label="Rapid yelp"][aria-pressed="true"]');
 await btn("Preview Rapid yelp on this device").click();
 await btn("Stop preview").click();
 for(const sound of (await api("/api/sirens")).sounds.slice(1)){
   const data=await api("/api/sirens/preview?id="+sound.id);
   const raw=Buffer.from(data.pcm,"base64");
   // Voice recordings include a half-second pause before repeating.
   if(sound.id==="vehicle-watch"){
     assert.equal(sound.ms,8480);
     assert(raw.subarray(-8000).equals(Buffer.alloc(8000)));
     assert(raw.subarray(0,-8000).equals(fs.readFileSync(path.resolve("assets/vehicle-watch-ur.pcm"))));
   }else assert.equal(raw.length,sound.ms*16);
 }
 await shot("sirens");
 await btn("Record voice").click();
 await btn("Stop recording").waitFor();
 await page.waitForTimeout(2100);
 await btn("Stop recording").click();
 await page.locator('[aria-label="Siren name"]').fill("Test voice");
 await btn("Preview voice recording").click();
 await btn("Stop preview").click();
 await shot("voice");
 await btn("Save sound").click();
 await btn("Test voice").click();
 await page.waitForSelector('.pickSound[aria-label="Test voice"][aria-pressed="true"]');
 const chosen=(await api("/api/sirens")).selected;
 assert.match(chosen,/^[0-9a-f]{16}$/);
 assert.equal(JSON.parse(fs.readFileSync(path.join(work,"config.json"))).siren_sounds.main,chosen);
 await page.setViewportSize({width:390,height:844});
 await shot("siren-phone");
 assert(await page.evaluate(()=>{const p=document.getElementById("hubPane");return p.scrollWidth<=p.clientWidth+1}));
 await btn("Camera default").click();
 await page.waitForSelector('.pickSound[aria-label="Camera default"][aria-pressed="true"]');
 page.once("dialog",dialog=>dialog.accept());
 await btn("Delete Test voice").click();
 await btn("Test voice").waitFor({state:"detached"});
 assert.equal((await api("/api/sirens")).selected,"camera");
 console.log("Selected, previewed, recorded, saved and deleted a fake microphone sample.");
 await open("recording");
 await btn("Change folder").click();
 await page.locator('[aria-label="Parent folder"]').fill(testDir);
 await shot("storage-phone");
 assert(await page.evaluate(()=>{const p=document.getElementById("hubPane");return p.scrollWidth<=p.clientWidth+1}));
 await btn("Save location").click();
 await btn("Use default").waitFor();
 assert.equal((await api("/api/storage")).path,custom);
 await page.setViewportSize({width:1400,height:890});
 await shot("storage");
 await api("/api/motion",{on:false});
 await page.waitForTimeout(600);
 await api("/api/motion",{on:true});
 await api("/api/record",{on:true});
 await page.waitForTimeout(4400);
 await api("/api/motion",{on:false});
 await page.waitForTimeout(700);
 // A clip already being written must finish in its original directory.
 await btn("Use default").click();
 await btn("Use default").waitFor({state:"detached"});
 assert.equal((await api("/api/storage")).path,folder);
 const manual=(await api("/api/record",{on:false})).file;
 const events=fs.readdirSync(custom).filter(n=>/^motion.*\.mp4$/.test(n)&&!n.includes("part"));
 assert(events.length>0);
 assert(fs.existsSync(path.join(custom,"thumbs",events[0]+".jpg")));
 assert(fs.existsSync(path.join(custom,manual)));
 const {clips}=await api("/api/clips");
 for(const file of [first,manual,events[0]]){
   assert(clips.some(c=>c.name===file));
   const status=await page.evaluate(async name=>(await fetch("/api/clip?name="+name,{headers:{Range:"bytes=0-99"}})).status,file);
   assert.equal(status,206);
 }
 await api("/api/protect",{name:manual,protected:true});
 assert(fs.existsSync(path.join(custom,manual.replace(".mp4",".keep"))));
 assert.equal(JSON.parse(fs.readFileSync(path.join(work,"config.json"))).recording_paths[0],"");
 console.log("Manual recording, motion, thumbnail, old/new playback, protection and default restore passed.");
};
