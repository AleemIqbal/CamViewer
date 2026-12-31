//! Google Drive v3. The only external destinations are Google's fixed endpoints.
//! No redirects, URLs from web content, refresh tokens or upload URLs in the UI.
use super::*;
use reqwest::blocking::{Client,RequestBuilder,Response};
use reqwest::header::{CONTENT_RANGE,LOCATION,RANGE};
use std::io::Read;
#[cfg(any(windows,test))]
use base64::{Engine,engine::general_purpose::URL_SAFE_NO_PAD};
#[cfg(any(windows,test))]
use sha2::{Sha256,Digest};

#[cfg(any(windows,test))]
pub const SCOPE:&str="https://www.googleapis.com/auth/drive.file";
const DRIVE:&str="https://www.googleapis.com";
const TOKEN:&str="https://oauth2.googleapis.com/token";
const FIELDS:&str="id,name,size,md5Checksum,createdTime,appProperties,trashed";
pub struct Google {
    client:Client,
    folders:Mutex<HashMap<String,(Instant,String)>>,
    #[cfg(test)] pub mock:Option<String>,
}
fn offline(_:impl std::fmt::Display)->Fail{other("Cannot reach Google Drive. Check your connection and retry.")}
fn invalid()->Fail{other("Google Drive returned an incomplete response.")}
fn parse(mut r:Response)->Res<Value>{
    let mut body=vec![];
    Read::by_ref(&mut r).take(8*1024*1024).read_to_end(&mut body).map_err(offline)?;
    let data:Value=serde_json::from_slice(&body).unwrap_or_default();
    if !r.status().is_success(){
        return Err(other(match (r.status().as_u16(),data["error"].as_str().or(data["error"]["errors"][0]["reason"].as_str()).unwrap_or("")) {
            // Google answers these with 401 too, so they must come before an expired permission.
            (_,"invalid_client"|"deleted_client")=>"Google did not accept CamViewer's sign-in setup. Update CamViewer, or disconnect and connect again.",
            (401,_)|(_,"invalid_grant")=>"Sign in to Google Drive again. Your permission has expired.",
            (403,"storageQuotaExceeded")| (507,_)=>"Google Drive is full. Free space and retry.",
            (429,_)|(403,"rateLimitExceeded"|"userRateLimitExceeded")=>"Google Drive is busy. Try again shortly.",
            (403,"accessNotConfigured")=>"Google Drive is not enabled for this CamViewer build.",
            (403,_)=>"Google denied access. Sign in again and allow CamViewer to use its Drive files.",
            (404,_)=>"The Google Drive item is unavailable.",
            (409,_)=>"This upload already exists. Checking the saved file.",
            _=>"Google Drive could not finish this request. Please retry.",
        }))
    }
    if data.is_object(){Ok(data)}else{Err(invalid())}
}
pub fn id(id:&str)->bool{!id.is_empty() && id.len()<200 && id.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'||c==b'_')}
fn value(data:&Value,key:&str)->Res<String>{data[key].as_str().filter(|s|!s.is_empty()).map(String::from).ok_or_else(invalid)}
pub fn count(data:&Value,key:&str)->u64{data[key].as_str().and_then(|s|s.parse().ok()).unwrap_or(0)}
fn encode(fields:&[(&str,&str)])->String{url::form_urlencoded::Serializer::new(String::new()).extend_pairs(fields.iter().copied()).finish()}

#[cfg(windows)]
pub fn launch(link:&str)->Res<()> {
    use windows::{core::HSTRING, Win32::{UI::Shell::ShellExecuteW,UI::WindowsAndMessaging::SW_SHOWNORMAL}};
    let handle=unsafe{ShellExecuteW(None,windows::core::w!("open"),&HSTRING::from(link),None,None,SW_SHOWNORMAL)};
    if handle.0 as isize<=32 {return Err(other("Windows could not open the default browser."))}
    Ok(())
}

#[derive(Clone,Default,Serialize,Deserialize)]
pub struct Login {
    pub client_id:String, pub client_secret:String, pub refresh:String, pub account:String,
}
#[cfg(any(windows,test))]
impl Login{
    /// The app's own Desktop client, fixed when CamViewer is built (see GOOGLE-DRIVE.md).
    /// Google issues a "secret" for Desktop clients but does not treat it as confidential:
    /// anyone can read it out of the program. PKCE and the one-time state protect the sign-in.
    pub fn app()->Option<Self>{
        Self::built(option_env!("CAMVIEWER_GOOGLE_CLIENT_ID"),option_env!("CAMVIEWER_GOOGLE_CLIENT_SECRET"))
    }
    pub fn built(client:Option<&str>,secret:Option<&str>)->Option<Self>{
        let (client,secret)=(client?.trim(),secret?.trim());
        (!client.is_empty() && !secret.is_empty())
            .then(||Self{client_id:client.into(),client_secret:secret.into(),..Self::default()})
    }
    /// Client IDs start with the Google Cloud project's number.
    pub fn same_project(&self,other:&Self)->bool{
        let number=|l:&Self|l.client_id.split_once('-').map(|(n,_)|n.to_string()).filter(|n|!n.is_empty());
        number(self).is_some() && number(self)==number(other)
    }
}
pub struct Pending {pub state:String, pub verifier:String, pub redirect:String, pub login:Login, pub start:Instant}
#[cfg(any(windows,test))]
impl Pending {
    pub fn new(port:u16,login:Login)->Res<(Self,String)>{
        let prefix=login.client_id.strip_suffix(".apps.googleusercontent.com").unwrap_or("");
        if !id(prefix) || login.client_secret.is_empty() || login.client_secret.len()>512 {
            return Err(bad("Select the JSON downloaded for a Google Desktop app OAuth client."))
        }
        let pending=Self{state:hex(&random::<32>()),verifier:URL_SAFE_NO_PAD.encode(random::<48>()),
            redirect:format!("http://127.0.0.1:{port}/drive/callback"),login,start:Instant::now()};
        let query=encode(&[("client_id",&pending.login.client_id),("redirect_uri",&pending.redirect),
            ("response_type","code"),("scope",SCOPE),("access_type","offline"),("prompt","consent select_account"),
            ("state",&pending.state),("code_challenge_method","S256"),
            ("code_challenge",&URL_SAFE_NO_PAD.encode(Sha256::digest(pending.verifier.as_bytes())))]);
        Ok((pending,format!("https://accounts.google.com/o/oauth2/v2/auth?{query}")))
    }
}

impl Google{
    #[allow(deprecated)] // Same explicit rustls provider as the camera client.
    pub fn new()->Res<Self>{
        let roots=rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config=rustls::ClientConfig::builder_with_provider(rustls::crypto::ring::default_provider().into())
            .with_safe_default_protocol_versions().map_err(offline)?.with_root_certificates(roots).with_no_client_auth();
        let client=Client::builder().tls_backend_preconfigured(config)
            .redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(90)).build().map_err(offline)?;
        Ok(Self{client,folders:Mutex::new(HashMap::new()),#[cfg(test)]mock:None})
    }
    fn base(&self)->&str{
        #[cfg(test)] if let Some(url)=&self.mock{return url}
        DRIVE
    }
    fn token(&self,fields:&[(&str,&str)])->Res<Value>{
        let url=TOKEN;
        #[cfg(test)] let url=self.mock.as_deref().unwrap_or(url);
        parse(self.client.post(url).header("Content-Type","application/x-www-form-urlencoded").body(encode(fields)).send().map_err(offline)?)
    }
    pub fn exchange(&self,p:Pending,code:&str)->Res<(Login,String)>{
        let mut login=p.login;
        let data=self.token(&[("client_id",&login.client_id),("client_secret",&login.client_secret),
            ("redirect_uri",&p.redirect),("grant_type","authorization_code"),("code",code),("code_verifier",&p.verifier)])?;
        login.refresh=value(&data,"refresh_token")?;
        Ok((login,value(&data,"access_token")?))
    }
    pub fn refresh(&self,login:&Login,previous:&str)->Res<String>{
        #[cfg(target_os="android")]
        if !login.account.is_empty(){return crate::android::drive_token(&login.account,previous)
            .ok_or_else(||other("Sign in to Google Drive again on this phone."))}
        let _=previous;
        let data=self.token(&[("client_id",&login.client_id),("client_secret",&login.client_secret),
            ("refresh_token",&login.refresh),("grant_type","refresh_token")])?;
        value(&data,"access_token")
    }
    fn api(&self,path:&str)->String{format!("{}/drive/v3/{path}",self.base())}
    fn send(&self,r:RequestBuilder,token:&str)->Res<Value>{
        parse(r.bearer_auth(token).send().map_err(offline)?)
    }
    pub fn about(&self,token:&str)->Res<Value>{
        self.send(self.client.get(self.api("about?fields=user(emailAddress,permissionId),storageQuota(limit,usage)")),token)
    }
    fn list(&self,token:&str,q:&str,fields:&str)->Res<Vec<Value>>{
        let mut page=String::new();let mut all=vec![];
        loop {
            let params=encode(&[("q",q),("fields",&format!("nextPageToken,files({fields})")),("spaces","drive"),("pageSize","1000")]);
            let mut url=self.api(&format!("files?{params}"));
            if !page.is_empty(){url.push('&');url.push_str(&encode(&[("pageToken",&page)]))}
            let mut data=self.send(self.client.get(url),token)?;
            all.append(data["files"].as_array_mut().ok_or_else(invalid)?);
            page=data["nextPageToken"].as_str().unwrap_or("").to_string();
            if page.is_empty(){return Ok(all)}
        }
    }
    pub fn library(&self,token:&str)->Res<Vec<Value>>{
        self.list(token,"trashed = false and appProperties has { key='camviewer' and value='recording' }",FIELDS)
    }
    fn folder(&self,token:&str,parent:&str,name:&str)->Res<String>{
        if !id(parent) || name.contains(['\'','\\']){return Err(invalid())}
        let q=format!("trashed = false and mimeType = 'application/vnd.google-apps.folder' and '{parent}' in parents and name = '{name}'");
        let folder=match self.list(token,&q,"id")?.pop(){
            Some(v)=>v,
            None=>self.send(self.client.post(self.api("files?fields=id")).header("Content-Type","application/json")
                .body(json!({"name":name,"parents":[parent],"mimeType":"application/vnd.google-apps.folder"}).to_string()),token)?
        };
        value(&folder,"id").and_then(|s|if id(&s){Ok(s)}else{Err(invalid())})
    }
    pub fn reserve(&self,token:&str)->Res<String>{
        let data=self.send(self.client.get(self.api("files/generateIds?count=1&space=drive")),token)?;
        data["ids"][0].as_str().filter(|s|id(s)).map(String::from).ok_or_else(invalid)
    }
    pub fn get(&self,token:&str,file:&str)->Res<Option<Value>>{
        if !id(file){return Err(invalid())}
        let r=self.client.get(self.api(&format!("files/{file}?fields={FIELDS}"))).bearer_auth(token).send().map_err(offline)?;
        if r.status().as_u16()==404{return Ok(None)}
        parse(r).map(Some)
    }
    pub fn media(&self,token:&str,file:&str,start:u64,end:u64)->Res<Response>{
        if !id(file){return Err(invalid())}
        let r=self.client.get(self.api(&format!("files/{file}?alt=media"))).header(RANGE,format!("bytes={start}-{end}"))
            .bearer_auth(token).send().map_err(offline)?;
        if r.status().as_u16()!=206 && !(start==0 && r.status().as_u16()==200 && r.content_length()==Some(end+1)){
            return Err(other("Cannot read this Drive recording. Refresh the list and retry."))
        }
        if r.status().as_u16()==206 && !r.headers().get(CONTENT_RANGE).and_then(|v|v.to_str().ok())
            .is_some_and(|s|s.starts_with(&format!("bytes {start}-{end}/"))){return Err(invalid())}
        Ok(r)
    }
    pub fn trash(&self,token:&str,file:&str)->Res<()>{
        if !id(file){return Err(invalid())}
        self.send(self.client.patch(self.api(&format!("files/{file}?fields=trashed"))).header("Content-Type","application/json")
            .body("{\"trashed\":true}"),token).map(|_|())
    }
    pub fn begin(&self,token:&str,j:&Job,device:&str)->Res<String>{
        let path=j.folders();
        let key=format!("{device}/{}",path.join("/"));
        let cached=self.folders.lock().unwrap().get(&key).filter(|(t,_)|t.elapsed().as_secs()<600).map(|(_,id)|id.clone());
        let parent=match cached{
            Some(id)=>id,
            None=>{
                let mut id=String::from("root");
                for name in path{id=self.folder(token,&id,&name)?;}
                let mut cache=self.folders.lock().unwrap();
                cache.retain(|_,(t,_)|t.elapsed().as_secs()<600);
                cache.insert(key.clone(),(Instant::now(),id.clone()));id
            }
        };
        let meta=json!({"id":j.file,"name":j.name,"parents":[parent],"appProperties":j.properties(device)});
        let url=format!("{}/upload/drive/v3/files?uploadType=resumable&fields={FIELDS}",self.base());
        let r=self.client.post(url).bearer_auth(token).header("X-Upload-Content-Type",j.mime())
            .header("X-Upload-Content-Length",j.size).header("Content-Type","application/json; charset=UTF-8")
            .body(meta.to_string()).send().map_err(offline)?;
        if !r.status().is_success(){
            self.folders.lock().unwrap().remove(&key);
            return Err(parse(r).err().unwrap_or_else(invalid))
        }
        let location=r.headers().get(LOCATION).and_then(|s|s.to_str().ok()).ok_or_else(invalid)?;
        self.session(location)?;
        Ok(location.into())
    }
    fn session(&self,link:&str)->Res<()>{
        if !link.starts_with(&format!("{}/upload/drive/",self.base())){return Err(invalid())}
        Ok(())
    }
    pub fn put(&self,token:&str,j:&Job,data:Vec<u8>)->Res<Upload>{
        self.session(&j.session)?;
        let range=if data.is_empty(){format!("bytes */{}",j.size)}
            else{format!("bytes {}-{}/{}",j.offset,j.offset+data.len() as u64-1,j.size)};
        let r=self.client.put(&j.session).bearer_auth(token).header(CONTENT_RANGE,range).header("Content-Type",j.mime())
            .header("Content-Length",data.len()).body(data).send().map_err(offline)?;
        match r.status().as_u16(){
            308=>{
                let next=match r.headers().get(RANGE){
                    None=>0,Some(v)=>v.to_str().ok().and_then(|s|s.strip_prefix("bytes=0-"))
                        .and_then(|s|s.parse::<u64>().ok()).filter(|n|*n<j.size).ok_or_else(invalid)?+1,
                };
                Ok(Upload::More(next))
            }
            404|410=>Ok(Upload::Expired),
            _=>parse(r).map(Upload::Done),
        }
    }
}
pub enum Upload {More(u64),Expired,Done(Value)}

