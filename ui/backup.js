// Direct Drive backup. The page never receives a Google access token or session URL.
(() => {
const bytes=n=>{
  let i=0;
  while(n>=1000 && i<4){n/=1000;i++}
  return (i?n.toFixed(1):n)+" "+["B","KB","MB","GB","TB"][i];
};
const kinds=[
  ["manual","Manual recordings"],["motion","All motion clips"],["people","People"],["animals","Animals"],
  ["theft","Possible theft"],["vehicles","Vehicles"],["protected","Protected videos"],["snapshots","Snapshots"]
];
const toggle=(key,title)=>'<label><input class="switch" role="switch" type="checkbox" name="'+key+'">'+title+'</label>';
const hours=Array.from({length:24},(_,h)=>'<option value="'+h+'">'+String(h).padStart(2,"0")+':00</option>').join("");
window.driveSettings=()=>{
  const root=document.createElement("section");
  root.id="backup";
  root.innerHTML=`
    <section class="driveCard">
      <div class="driveHeading"><svg aria-hidden="true"><use href="#i-drive"/></svg>
        <div><h3>Google Drive</h3><p class="driveAccount">Checking connection…</p></div>
        <strong class="driveState"></strong>
      </div>
      <div class="backupStats" hidden>
        <progress aria-label="Google storage used" value="0" max="100"></progress>
        <p class="driveStorage"></p>
        <div class="driveTotals">
          <span>Uploaded today<b id="driveBytes"></b></span><span>Pending<b id="driveCount"></b></span>
          <span>Failed<b id="driveFailed"></b></span><span>Last backup<b id="driveLast"></b></span>
        </div>
        <div class="driveJob"><p></p><progress aria-label="Current upload progress" max="100" value="0"></progress></div>
        <div class="driveActions">
          <button id="backupPause">Pause</button><button id="backupRetry">Retry failed</button>
          <button id="backupClear">Remove failed</button><button id="backupOff">Disconnect</button>
        </div>
      </div>
      <p class="driveError" role="alert" hidden></p>
      <div class="driveIntro" hidden>
        <p>Back up selected clips directly to your Google Drive. CamViewer can access files it creates or you share with it. Automatic backup starts off.</p>
        <p id="driveReady" hidden></p>
        <div id="driveDesktop" hidden>
          <p>This build of CamViewer has no Google sign-in of its own, so it needs yours.</p>
          <ol><li>In Google Cloud, enable the Google Drive API and configure the consent screen. Add your email as a test user if needed.</li>
          <li>Create an OAuth client of type <b>Desktop app</b> and download its JSON file.</li>
          <li>Choose that file here and continue in your browser.</li></ol>
          <button id="driveConsole">Open Google Cloud</button>
          <label id="driveFileLabel">Desktop client JSON<input type="file" accept=".json,application/json" id="driveClient"></label>
        </div>
      </div>
      <div id="driveAndroid" hidden>
        <p>If sign-in keeps failing, include these app details when you report it.</p>
        <p id="driveSignature"></p>
      </div>
      <div class="driveActions" id="driveSignIn" hidden>
        <button class="btn" id="driveConnect">Connect Google Drive</button>
        <button id="driveCancelAuth" hidden>Cancel sign-in</button>
      </div>
    </section>
    <form id="drivePolicy" hidden>
      <div class="driveCard">
        <div class="driveAuto">${toggle("auto","Automatic backup")}</div>
        <p>Back up new recordings from all cameras on this device. Any selected category qualifies. Camera detection and recording settings still apply. Turning protection on also queues that clip if Protected videos is enabled.</p>
        <div class="driveKinds">${kinds.map(c=>toggle(...c)).join("")}</div>
        <p>Snapshots are saved to Drive as photos. View them in your CamViewer folder on Drive.</p>
      </div>
      <div class="driveCard">
        <h3>Network & schedule</h3>
        ${toggle("adaptive","Slow uploads when live FPS drops")}
        <div class="wifiOnly">${toggle("wifi","Only upload over Wi-Fi")}</div>
        <div class="driveFields">
          <label>Speed limit (KiB/s)<input name="kbps" type="number" min="0" max="102400" required></label>
          <label>Start<select name="start">${hours}</select></label>
          <label>End<select name="end">${hours}</select></label>
        </div>
        <p>Use 0 for unlimited speed or enter at least 32. Matching start and end times allow uploads all day. Times are local.</p>
      </div>
      <div class="driveCard">
        <h3>Cloud storage</h3>
        <div class="driveFields keepFields">
          <label>Video limit (GB)<input type="number" min="0" max="100000" name="limit" required></label>
          <label>Keep videos<select name="days"><option value="0">Forever</option>${[3,7,15,30,90].map(d=>'<option value="'+d+'">'+d+' days</option>').join("")}</select></label>
        </div>
        <p>Use 0 for no extra limit. Uploads pause at the limit. Expired, unprotected video backups from this device go to Drive trash. Local originals stay in place.</p>
      </div>
      <div class="driveActions">
        <button type="submit" class="btn">Save settings</button>
        <button type="button" id="backupExisting">Back up existing clips</button>
        <button type="button" id="backupEmpty">Clear queue</button>
      </div>
      <p id="driveBackground"></p>
    </form>`;
  const get=id=>root.querySelector(id),form=get("form"),field=name=>form.elements.namedItem(name);
  const hide=(id,off)=>get(id).hidden=off,set=(id,text)=>get(id).textContent=text;
  let last=null,busy=false,loading=false,dirty=false,reset=false;
  const error=msg=>{hide(".driveError",!msg);set(".driveError",msg||"")};
  function paint(s){
    const connected=s.connected,init=!last || last.connected!==connected || reset;
    if(init && last && last.connected!==connected)document.dispatchEvent(new Event("drive-account"));
    reset=false;last=s;
    set(".driveAccount",connected?s.email:s.pending?"Finish sign-in with Google":"Direct cloud backup");
    set(".driveState",s.pending?"Signing in…":connected?s.status||"Connected":"Not connected");
    get(".driveState").classList.toggle("online",connected && !s.paused);
    hide(".driveIntro",connected || s.pending);hide("#driveSignIn",connected && !s.error && !s.pending);
    const ready=s.android||s.configured;
    hide("#driveDesktop",ready);hide("#driveReady",!ready);hide("#driveAndroid",!s.android||!s.authFailed||s.pending);
    set("#driveReady",s.android?"Choose your Google account and allow access. There is nothing else to set up.":"Sign in with your Google account in your browser, then return here. There is nothing else to set up.");
    if(init && s.android)set("#driveSignature",window.phone?.driveRegistration?.()||"com.camviewer.app");
    hide("#driveConnect",s.pending);hide("#driveCancelAuth",!s.pending);
    set("#driveConnect",connected?"Sign in again":"Connect Google Drive");
    hide("form",!connected);hide(".backupStats",!connected);
    error(s.error);
    if(!connected)return;
    const bar=get(".backupStats>progress");
    bar.hidden=!s.limit;
    bar.value=s.limit?100*s.usage/s.limit:0;
    set(".driveStorage",bytes(s.usage)+" used"+(s.limit?" of "+bytes(s.limit):"")+" across Google storage");
    set("#driveBytes",bytes(s.bytes));set("#driveCount",s.count);set("#driveFailed",s.failed);
    set("#driveLast",s.last?new Date(s.last*1000).toLocaleString([],{month:"short",day:"numeric",hour:"2-digit",minute:"2-digit"}):"—");
    hide(".driveJob",!s.current);
    if(s.current){
      const j=s.current;
      set(".driveJob p",j.name+" · "+bytes(j.offset)+" / "+bytes(j.size));
      get(".driveJob progress").value=100*j.offset/Math.max(1,j.size);
    }
    set("#backupPause",s.paused?"Resume":"Pause");
    hide("#backupClear",!s.failed);hide("#backupRetry",!s.failed && !s.error && s.status!=="Storage limit reached");
    hide("#backupEmpty",!s.count);
    hide(".wifiOnly",!s.android);
    if(init){
      dirty=false;
      for(const [k,v] of Object.entries(s.policy)){
        const el=field(k);if(!el)continue;
        if(el.type==="checkbox")el.checked=v;else el.value=v;
      }
      set("#driveBackground",s.android?"Uploads run while CamViewer is active or background monitoring is running.":"Keep CamViewer running in the system tray to continue uploading in the background.");
    }
  }
  let localError="";
  async function update(){
    if(loading||busy)return;
    loading=true;
    try{const s=await api("/api/drive/status");if(!busy){paint(s);if(localError)error(localError)}}
    catch(e){error(e.message)}
    finally{loading=false}
  }
  async function act(route,body={},message=""){
    if(busy)return;
    busy=true;localError="";
    try{
      const result=await api("/api/drive/"+route,body);
      if(result.nonce)window.phone.connectDrive(result.nonce);
    if(route==="policy")reset=true;
    if(route==="disconnect")get("#driveClient").value="";
      if(route==="existing")toast(result.added+" recordings added to the queue");
      else if(message)toast(message);
    }catch(e){localError=e.message;error(e.message);toast(e.message)}
    finally{busy=false;update()}
  }
  get("#driveConsole").onclick=()=>act("console");
  get("#driveConnect").onclick=async()=>{
    let info={};
    if(!last?.android && !last?.configured){
      const f=get("#driveClient").files[0];
      if(!f || f.size>65536){localError="Choose the Desktop app JSON file from Google Cloud.";return error(localError)}
      try{
        const {client_id,client_secret}=JSON.parse(await f.text()).installed;
        if(!client_id||!client_secret)throw Error();
        info={installed:{client_id,client_secret}};
      }catch{localError="Choose a valid Desktop app OAuth client JSON file.";return error(localError)}
    }
    act("connect",info);
  };
  get("#driveCancelAuth").onclick=()=>act("cancel");
  get("#backupPause").onclick=()=>act("pause",{paused:!last.paused});
  get("#backupRetry").onclick=()=>act("retry");
  get("#backupClear").onclick=()=>{if(confirm("Remove failed uploads from the queue? Local recordings will stay in place."))act("clear",{failed:true})};
  get("#backupEmpty").onclick=()=>{if(confirm("Clear pending uploads and turn off automatic backup? This leaves your local recordings and uploaded files in place."))act("clear")};
  get("#backupOff").onclick=()=>{if(confirm("Forget this Google account, queue and backup settings on this device? Drive files stay in place. You can revoke access from your Google account."+
    (last.otherProject?"\n\nThis account was connected with your own JSON file. CamViewer cannot use that file to connect again, so backups made so far will no longer appear under Playback → Drive. They stay in your Google Drive.":"")))act("disconnect")};
  form.oninput=()=>{dirty=true;localError=""};
  get("#backupExisting").onclick=()=>{
    if(dirty)return toast("Save your settings first.");
    if(confirm("Queue all existing local videos matching your selected categories for "+last.email+"?"))act("existing");
  };
  form.onsubmit=e=>{
    e.preventDefault();
    const policy=Object.fromEntries([...form.elements].filter(el=>el.name).map(el=>[el.name,el.type==="checkbox"?el.checked:+el.value]));
    if(policy.days && policy.days!==last.policy.days && !confirm("Move unprotected video backups from this device older than "+policy.days+" days to Google Drive trash? This also applies to existing backups."))return;
    act("policy",policy,"Backup settings saved");
  };
  update();
  const timer=setInterval(()=>{if(!root.isConnected || !$("#hub").open)clearInterval(timer);else update()},2000);
  return root;
};
})();
