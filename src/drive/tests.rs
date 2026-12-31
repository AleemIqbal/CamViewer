use super::*;
use md5::Digest;
use std::net::TcpListener;
#[test]
fn schedule_filters_and_seek(){
    let p=Policy{people:true,theft:true,start:22,end:6,..Policy::default()};
    assert!(p.window(22) && p.window(2) && !p.window(6) && !p.window(15));
    let mut j=Job{name:"motion_2026-12-01_01-02-03.mp4".into(),tags:vec!["Animal".into()],..Job::default()};
    assert!(!p.accepts(&j));
    j.tags.push("Person".into());assert!(p.accepts(&j));
    j.tags.push("Possible theft".into());assert_eq!(j.priority(),0);
    assert_eq!(media_range("bytes=2-99",9),Some((2,8,206)));
    assert_eq!(media_range("bytes=-3",9),Some((6,8,206)));
    assert_eq!(media_range("bytes=4-",9),Some((4,8,206)));
    assert_eq!(media_range("bytes=10-12",9),None);
    assert!(Policy{auto:true,..Policy::default()}.validate().is_err());
    assert!(Policy{days:1,..Policy::default()}.validate().is_err());
}
#[test]
fn oauth_scope_and_one_time_state(){
    let login=Login{client_id:"app-123.apps.googleusercontent.com".into(),client_secret:"secret".into(),..Login::default()};
    let (a,url)=Pending::new(12345,login.clone()).unwrap();
    let (b,_)=Pending::new(12345,login).unwrap();
    let p=url::Url::parse(&url).unwrap();
    let args=p.query_pairs().collect::<HashMap<_,_>>();
    assert_eq!(p.host_str(),Some("accounts.google.com"));
    assert_eq!(args["scope"],google::SCOPE);assert_eq!(args["redirect_uri"],"http://127.0.0.1:12345/drive/callback");
    assert_eq!(args["code_challenge_method"],"S256");assert_ne!(a.state,b.state);assert_ne!(a.verifier,b.verifier);
    assert!(!url.contains("secret") && !url.contains(&a.verifier));
}
#[test]
fn built_in_client_needs_no_json(){
    const APP:&str="123-new.apps.googleusercontent.com";
    let make=|id:&str,secret:&str|Login{client_id:id.into(),client_secret:secret.into(),refresh:"old-refresh".into(),..Login::default()};
    assert!(Login::built(None,None).is_none() && Login::built(Some(APP),None).is_none() && Login::built(Some(APP),Some(" ")).is_none());
    let root=std::env::temp_dir().join(format!("cam-drive-client-{}",hex(&random::<10>())));
    let mut d=Drive::open(&root,Storage::new(root.join("recordings"),None),4321);
    let json=json!({"installed":{"client_id":"999-own.apps.googleusercontent.com","client_secret":"own-secret"}});
    // Without a built-in client, the owner's own file still works.
    d.app=None;assert_eq!(d.status()["configured"],false);
    assert!(Pending::new(4321,d.desktop(&Login::default(),&json!({}))).is_err());
    assert_eq!(d.desktop(&Login::default(),&json).client_id,"999-own.apps.googleusercontent.com");
    // With one, no file is needed and a supplied one is ignored.
    d.app=Login::built(Some(APP),Some("app-secret"));
    assert_eq!(d.status()["configured"],true);assert_eq!(d.status()["connected"],false);
    assert_eq!(d.desktop(&Login::default(),&json).client_id,APP);
    let (p,url)=Pending::new(4321,d.desktop(&Login::default(),&json!({}))).unwrap();
    let url=url::Url::parse(&url).unwrap();let args=url.query_pairs().collect::<HashMap<_,_>>();
    assert_eq!(args["client_id"],APP);assert_eq!(args["scope"],"https://www.googleapis.com/auth/drive.file");
    assert_eq!(args["code_challenge_method"],"S256");assert_ne!(args["code_challenge"],p.verifier.as_str());
    assert!(!url.as_str().contains("app-secret") && !d.status().to_string().contains("app-secret"));
    // Same project: move to the app's client. Another project: stay, or its backups would vanish from the list.
    assert_eq!(d.desktop(&make("123-old.apps.googleusercontent.com","x"),&json!({})).client_id,APP);
    let other=d.desktop(&make("999-own.apps.googleusercontent.com","own-secret"),&json!({}));
    assert_eq!((other.client_id.as_str(),other.client_secret.as_str()),("999-own.apps.googleusercontent.com","own-secret"));
}
#[test]
#[cfg(windows)]
fn sign_in_sends_pkce_and_refresh_keeps_its_client(){
    let root=std::env::temp_dir().join(format!("cam-drive-signin-{}",hex(&random::<10>())));
    fs::create_dir_all(&root).unwrap();
    let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
    let base=format!("http://{}",listener.local_addr().unwrap());
    let forms=Arc::new(Mutex::new(vec![]));let sent=forms.clone();
    std::thread::spawn(move||crate::http::serve(listener,move|q,r|{
        if q.method=="POST" && q.path=="/"{
            sent.lock().unwrap().push(url::form_urlencoded::parse(&q.body).into_owned().collect::<HashMap<String,String>>());
            return r.json(200,&json!({"access_token":"fake-token","refresh_token":"fake-refresh"}))
        }
        r.json(200,&json!({"user":{"permissionId":"user1","emailAddress":"fake@example.org"}}))
    }));
    let mut d=Drive::open(&root,Storage::new(root.join("recordings"),None),4321);
    let mut g=Google::new().unwrap();g.mock=Some(base);assert!(d.client.set(g).is_ok());
    d.app=Login::built(Some("123-app.apps.googleusercontent.com"),Some("first-secret"));
    let (p,_)=Pending::new(4321,d.desktop(&Login::default(),&json!({}))).unwrap();
    let verifier=p.verifier.clone();
    let (login,token)=d.google().unwrap().exchange(p,"fake-code").unwrap();
    d.accept(0,login,token).unwrap();assert_eq!(d.status()["connected"],true);
    let refresh=|d:&Drive|{d.state.lock().unwrap().expires=0;let v=d.state.lock().unwrap().version;d.access(v).unwrap();};
    // A newer build with a renewed secret keeps the sign-in.
    d.app=Login::built(Some("123-app.apps.googleusercontent.com"),Some("second-secret"));refresh(&d);
    // A newer build with another client must not present this refresh token as its own.
    d.app=Login::built(Some("123-other.apps.googleusercontent.com"),Some("third-secret"));refresh(&d);
    let f=forms.lock().unwrap();assert_eq!(f.len(),3);
    assert_eq!(f[0]["code_verifier"],verifier);assert_eq!(f[0]["grant_type"],"authorization_code");
    assert_eq!(f[0]["redirect_uri"],"http://127.0.0.1:4321/drive/callback");
    assert_eq!(f[1]["client_secret"],"second-secret");assert_eq!(f[1]["refresh_token"],"fake-refresh");
    assert_eq!((f[2]["client_id"].as_str(),f[2]["client_secret"].as_str()),("123-app.apps.googleusercontent.com","second-secret"));
    fs::remove_dir_all(&root).unwrap();
}
#[test]
#[cfg(windows)]
fn rejected_client_and_renewed_secret(){
    const APP:&str="123-app.apps.googleusercontent.com";
    let root=std::env::temp_dir().join(format!("cam-drive-secret-{}",hex(&random::<10>())));
    fs::create_dir_all(&root).unwrap();
    let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
    let base=format!("http://{}",listener.local_addr().unwrap());
    std::thread::spawn(move||crate::http::serve(listener,move|q,r|{
        if q.method=="POST" && q.path=="/"{
            let form=url::form_urlencoded::parse(&q.body).into_owned().collect::<HashMap<String,String>>();
            return match form["client_secret"].as_str(){
                "new-secret"=>r.json(200,&json!({"access_token":"fake-token"})),
                "expired"=>r.json(400,&json!({"error":"invalid_grant"})),
                _=>r.json(401,&json!({"error":"invalid_client"})),
            }
        }
        if q.header("authorization")=="Bearer stale"{return r.json(401,&json!({"error":{"errors":[{"reason":"authError"}]}}))}
        r.json(200,&json!({"user":{"permissionId":"user1","emailAddress":"fake@example.org"}}))
    }));
    let open=|app:Option<Login>|{
        let mut d=Drive::open(&root,Storage::new(root.join("recordings"),None),4321);
        let mut g=Google::new().unwrap();g.mock=Some(base.clone());assert!(d.client.set(g).is_ok());d.app=app;d
    };
    let secret=|d:&Drive|d.state.lock().unwrap().saved.login.client_secret.clone();
    let d=open(None);
    d.accept(0,Login{client_id:APP.into(),client_secret:"old-secret".into(),refresh:"fake-refresh".into(),..Login::default()},"fake-token".into()).unwrap();
    // A rejected client is not an expired permission, though Google uses 401 for both.
    let d=open(None);
    let text=d.access(0).err().unwrap().text;
    assert!(text.contains("sign-in setup") && text.contains("disconnect"),"{text}");
    assert!(d.google().unwrap().about("stale").err().unwrap().text.contains("expired"));
    let expired=Login{client_secret:"expired".into(),..Login::default()};
    assert!(d.google().unwrap().refresh(&expired,"").err().unwrap().text.contains("expired"));
    // A secret Google refuses is not kept. One it accepts is, even for a later build without this client.
    let d=open(Login::built(Some(APP),Some("wrong-secret")));
    assert!(d.access(0).is_err());assert_eq!(secret(&d),"old-secret");
    let d=open(Login::built(Some(APP),Some("new-secret")));
    d.access(0).unwrap();assert_eq!(secret(&d),"new-secret");
    let d=open(None);assert_eq!(secret(&d),"new-secret");d.access(0).unwrap();
    // Only an account from another project gets the warning before disconnecting.
    assert_eq!(d.status()["otherProject"],false);
    assert_eq!(open(Login::built(Some("123-next.apps.googleusercontent.com"),Some("s"))).status()["otherProject"],false);
    let mut d=open(Login::built(Some("999-app.apps.googleusercontent.com"),Some("s")));
    assert_eq!(d.status()["otherProject"],true);
    d.command("disconnect",&json!({})).unwrap();assert_eq!(d.status()["otherProject"],false);
    assert_eq!(d.status()["authFailed"],false);
    d.state.get_mut().unwrap().auth_error="Sign-in failed.".into();assert_eq!(d.status()["authFailed"],true);
    fs::remove_dir_all(&root).unwrap();
}
#[test]
#[cfg(windows)]
fn sign_in_reply_is_checked_and_used_once(){
    let root=std::env::temp_dir().join(format!("cam-drive-callback-{}",hex(&random::<10>())));
    fs::create_dir_all(&root).unwrap();
    let listen=||{let l=TcpListener::bind(("127.0.0.1",0)).unwrap();let a=l.local_addr().unwrap();(l,a)};
    let (listener,google)=listen();
    let calls=Arc::new(Mutex::new(0));let count=calls.clone();
    std::thread::spawn(move||crate::http::serve(listener,move|q,r|{
        if q.method=="POST"{*count.lock().unwrap()+=1;return r.json(200,&json!({"access_token":"fake-token","refresh_token":"fake-refresh"}))}
        r.json(200,&json!({"user":{"permissionId":"user1","emailAddress":"fake@example.org"}}))
    }));
    let mut d=Drive::open(&root,Storage::new(root.join("recordings"),None),4321);
    d.app=Login::built(Some("123-app.apps.googleusercontent.com"),Some("fake-secret"));
    let mut g=Google::new().unwrap();g.mock=Some(format!("http://{google}"));assert!(d.client.set(g).is_ok());
    let d=Arc::new(d);let handler=d.clone();
    let (listener,address)=listen();
    std::thread::spawn(move||crate::http::serve(listener,move|q,r|handler.callback(q,r)));
    let visit=|query:&str|{
        use std::io::Write;
        let mut s=std::net::TcpStream::connect(address).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(s,"GET /drive/callback?{query} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n").unwrap();
        let mut reply=vec![];let _=s.read_to_end(&mut reply);String::from_utf8(reply).unwrap()
    };
    // Connect without opening a browser.
    let begin=||{
        let (p,_)=Pending::new(4321,d.desktop(&Login::default(),&json!({}))).unwrap();
        let state=p.state.clone();d.state.lock().unwrap().auth=Some(p);state
    };
    let refused=|query:&str|assert!(visit(query).starts_with("HTTP/1.1 400"),"{query}");
    let state=begin();
    refused("state=wrong&code=c");assert_eq!(d.status()["pending"],true);
    let reply=visit(&format!("state={state}&code=c"));
    assert!(reply.contains("Google Drive connected") && !reply.contains("fake-"));
    assert_eq!(d.status()["connected"],true);
    refused(&format!("state={state}&code=c"));
    // Declining leaves the current account connected.
    let state=begin();visit(&format!("state={state}&error=access_denied"));
    assert_eq!(d.status()["connected"],true);assert_eq!(d.status()["authFailed"],true);
    let state=begin();d.command("cancel",&json!({})).unwrap();refused(&format!("state={state}&code=c"));
    let state=begin();d.state.lock().unwrap().auth.as_mut().unwrap().start=Instant::now()-Duration::from_secs(601);
    refused(&format!("state={state}&code=c"));
    assert_eq!(*calls.lock().unwrap(),1);
    fs::remove_dir_all(&root).unwrap();
}
#[test]
#[cfg(windows)]
fn upload_interrupt_reopen_verify_and_play(){
    let root=std::env::temp_dir().join(format!("cam-drive-{}",hex(&random::<10>())));
    let folder=root.join("recordings");fs::create_dir_all(&folder).unwrap();
    let name="rec_2026-12-31_00-05-00.mp4";
    let data=vec![3u8;1_300_000];
    let checksum=hex(&md5::Md5::digest(&data));
    fs::write(folder.join(name),&data).unwrap();
    let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
    let base=format!("http://{}",listener.local_addr().unwrap());
    let endpoint=base.clone();
    let seen=Arc::new(Mutex::new(Vec::<u8>::new()));let bytes=seen.clone();
    let meta=json!({"id":"f123","name":name,"size":data.len().to_string(),"md5Checksum":checksum,
        "appProperties":{"camviewer":"recording","clip":name,"protected":"false"}});
    let probes=Arc::new(Mutex::new(0));let calls=probes.clone();
    std::thread::spawn(move||crate::http::serve(listener,move|q,r|{
        if q.path=="/" && q.method=="POST" {return r.json(200,&json!({"access_token":"fake-token"}))}
        if q.header("authorization")!="Bearer fake-token" {return r.json(401,&json!({}))}
        match (q.method.as_str(),q.path.as_str()){
            ("GET","/drive/v3/about")=>r.json(200,&json!({"user":{"permissionId":"user1","emailAddress":"fake@example.org"},"storageQuota":{"limit":"1000000000","usage":"1000"}})),
            ("GET","/drive/v3/files/generateIds")=>r.json(200,&json!({"ids":["f123"]})),
            ("GET","/drive/v3/files") if q.get("q").contains("appProperties")=>r.json(200,&json!({"files":[meta]})),
            ("GET","/drive/v3/files")=>r.json(200,&json!({"files":[{"id":"dir"}]})),
            ("GET","/drive/v3/files/f123") if q.get("alt")=="media"=>{
                assert_eq!(q.header("range"),"bytes=10-19");
                r.send(206,"video/mp4",&[("Content-Range","bytes 10-19/1300000")],&[3;10])
            }
            ("GET","/drive/v3/files/f123")=>r.json(404,&json!({})),
            ("POST","/upload/drive/v3/files")=>{
                assert_eq!(q.get("uploadType"),"resumable");
                let meta:Value=serde_json::from_slice(&q.body).unwrap();assert_eq!(meta["id"],"f123");
                r.send(200,"text/plain",&[("Location",&format!("{endpoint}/upload/drive/v3/files?upload_id=fake-session"))],b"")
            }
            ("PUT","/upload/drive/v3/files")=>{
                let mut buf=bytes.lock().unwrap();
                if q.body.is_empty(){assert_eq!(q.header("content-range"),"bytes */1300000");*calls.lock().unwrap()+=1;}
                else{
                    assert_eq!(q.header("content-range"),format!("bytes {}-{}/1300000",buf.len(),buf.len()+q.body.len()-1));
                    buf.extend_from_slice(&q.body);
                }
                if buf.len()==1_300_000{r.json(200,&meta)}
                else{r.send(308,"text/plain",&[("Range",&format!("bytes=0-{}",buf.len()-1))],b"")}
            }
            _=>r.json(500,&json!({})),
        }
    }));
    let open=||{
        let drive=Drive::open(&root,Storage::new(folder.clone(),None),9999);
        let mut g=Google::new().unwrap();g.mock=Some(base.clone());assert!(drive.client.set(g).is_ok());drive
    };
    let d=open();let request=json!({"name":name});
    assert!(d.command("queue",&request).is_err());
    d.accept(0,Login{refresh:"sensitive-refresh".into(),..Default::default()},"fake-token".into()).unwrap();
    assert!(d.command("queue",&json!({"name":"../config.json"})).is_err());
    d.command("queue",&request).unwrap();d.command("queue",&request).unwrap();
    d.command("pause",&json!({"paused":true})).unwrap();d.tick(false);
    assert_eq!(d.status()["count"],1);assert_eq!(d.status()["status"],"Paused");
    d.command("pause",&json!({"paused":false})).unwrap();
    for _ in 0..3{d.tick(false);}
    assert_eq!(seen.lock().unwrap().len(),1_048_576,"{}",d.status());
    let stored=fs::read(&d.path).unwrap();
    for text in ["sensitive-refresh","fake-session","fake-token",name]{
        assert!(!stored.windows(text.len()).any(|w|w==text.as_bytes()));
        if text!=name{assert!(!d.status().to_string().contains(text))}
    }
    drop(d);
    let d=open();
    for _ in 0..4{d.tick(false);}
    assert_eq!(*probes.lock().unwrap(),1);assert_eq!(*seen.lock().unwrap(),data);
    assert_eq!(d.status()["count"],0);assert_eq!(d.status()["bytes"],1300000);
    assert_eq!(d.command("queue",&request).unwrap()["complete"],true);
    assert_eq!(d.library().unwrap()["clips"][0]["drive"],"f123");
    let mut chunk=vec![];d.google().unwrap().media("fake-token","f123",10,19).unwrap().read_to_end(&mut chunk).unwrap();
    assert_eq!(chunk,vec![3;10]);
    d.command("disconnect",&json!({})).unwrap();
    assert!(d.library().is_err());assert_eq!(fs::read(folder.join(name)).unwrap(),data);
    assert!(!open().status()["connected"].as_bool().unwrap());
    fs::remove_dir_all(&root).unwrap();
}
#[test]
#[cfg(windows)]
fn automatic_selection_protection_and_snapshots(){
    let root=std::env::temp_dir().join(format!("cam-drive-auto-{}",hex(&random::<10>())));
    let folder=root.join("recordings");fs::create_dir_all(&folder).unwrap();
    let d=Drive::open(&root,Storage::new(folder.clone(),None),1234);
    let old="rec_2026-12-28_01-00-00.mp4";
    fs::write(folder.join(old),b"old").unwrap();
    let previous=SystemTime::now()-Duration::from_secs(3600);
    fs::File::options().write(true).open(folder.join(old)).unwrap().set_modified(previous).unwrap();
    {
        let mut s=d.state.lock().unwrap();
        s.saved.user="test".into();s.saved.email="mock@example.com".into();
    }
    d.command("policy",&json!({"auto":true,"people":true,"protected":true,"snapshots":true,"manual":true})).unwrap();
    let motion="motion_2026-12-28_01-01-02_000000.mp4";
    let skipped="motion_2026-12-28_01-01-05_000000.mp4";
    let partial="rec_2026-12-28_01-03-00.part.mp4";
    for name in [motion,skipped,partial]{fs::write(folder.join(name),b"video").unwrap();}
    fs::write(folder.join(motion).with_extension("json"),br#"{"tags":["Person"]}"#).unwrap();
    std::thread::sleep(Duration::from_millis(1250));
    assert_eq!(d.scan(0,false).unwrap(),1);
    assert_eq!(d.status()["current"]["name"],motion);
    assert_eq!(d.scan(0,false).unwrap(),0);
    assert_eq!(d.scan(0,true).unwrap(),1);
    fs::write(folder.join(skipped).with_extension("keep"),b"").unwrap();
    d.protected(skipped,&folder.join(skipped)).unwrap();
    assert_eq!(d.status()["count"],3);
    d.snapshot(b"fake jpeg","main").unwrap();assert_eq!(d.status()["count"],4);
    let temp=root.join("drive-pending");
    assert_eq!(fs::read_dir(&temp).unwrap().count(),1);
    d.command("clear",&json!({})).unwrap();
    assert_eq!(fs::read_dir(&temp).unwrap().count(),0);
    assert_eq!(d.status()["count"],0);assert_eq!(d.status()["policy"]["auto"],false);
    assert_eq!(fs::read(folder.join(skipped)).unwrap(),b"video");
    fs::remove_dir_all(&root).unwrap();
}
#[test]
#[cfg(windows)]
fn cleanup_requires_proof_of_upload_and_respects_protection(){
    let root=std::env::temp_dir().join(format!("cam-drive-retain-{}",hex(&random::<10>())));
    let folder=root.join("recordings");fs::create_dir_all(&folder).unwrap();
    let d=Drive::open(&root,Storage::new(folder.clone(),None),1234);
    let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
    let mut g=Google::new().unwrap();g.mock=Some(format!("http://{}",listener.local_addr().unwrap()));assert!(d.client.set(g).is_ok());
    let mut files=vec![];
    {
        let mut s=d.state.lock().unwrap();
        s.saved.user="test1".into();s.token="fake-token".into();s.expires=now()+600;
        for i in 0..9 {
            let id=format!("id{i}");let name=format!("rec_2026-12-28_01-00-0{i}.mp4");
            if i!=2{s.saved.done.insert(name.clone(),Receipt{file:if i==3{"other".into()}else{id.clone()},size:128,modified:0,keep:i==5});}
            if i==4{fs::write(folder.join(&name).with_extension("keep"),b"").unwrap();}
            files.push(json!({"name":name,"id":id,"size":"128","createdTime":if i==6{"2090-01-01T00:00:00Z"}else{"2020-01-01T00:00:00Z"},
                "appProperties":{"camviewer":"recording","clip":name,"device":if i==8{"other"}else{&s.saved.device},
                    "protected":if i==1{"true"}else{"false"},"tags":if i==7{"Possible theft"}else{"Motion"}}}));
        }
    }
    let removed=Arc::new(Mutex::new(vec![]));let trash=removed.clone();
    std::thread::spawn(move||crate::http::serve(listener,move|q,r|{
        if q.path=="/drive/v3/about"{return r.json(200,&json!({"storageQuota":{"usage":"4000"}}))}
        if q.path=="/drive/v3/files"{return r.json(200,&json!({"files":files}))}
        if q.method=="PATCH"{
            assert_eq!(serde_json::from_slice::<Value>(&q.body).unwrap(),json!({"trashed":true}));
            trash.lock().unwrap().push(q.path.clone());
            return r.json(200,&json!({"trashed":true}))
        }
        r.json(500,&json!({}))
    }));
    d.tick(false);assert!(removed.lock().unwrap().is_empty());
    d.command("policy",&json!({"days":30})).unwrap();
    d.tick(false);
    assert_eq!(*removed.lock().unwrap(),vec!["/drive/v3/files/id0"]);
    fs::remove_dir_all(&root).unwrap();
}

