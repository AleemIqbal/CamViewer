//! The first directory receives new recordings. Previous directories remain
//! readable, so changing drives never copies, moves or deletes an existing clip.
use crate::util::*;
use serde_json::{json, Value};
use std::{fs, io::Write, path::PathBuf, sync::{Arc,Mutex}};

pub struct Storage {
    default: PathBuf,
    folders: Mutex<Vec<PathBuf>>,
}
const DIRECTORY: &str = "CamViewer Recordings";
impl Storage {
    pub fn new(default:PathBuf, saved:Option<&Value>) -> Arc<Self> {
        let mut folders=vec![];
        for raw in saved.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            let p=if raw.is_empty(){default.clone()}else{PathBuf::from(raw)};
            if (p==default || (p.is_absolute() && p.ends_with(DIRECTORY))) && !folders.contains(&p) {
                folders.push(p);
            }
        }
        if !folders.contains(&default) { folders.push(default.clone()); }
        Arc::new(Self{default,folders:Mutex::new(folders)})
    }
    pub fn all(&self)->Vec<PathBuf>{ self.folders.lock().unwrap().clone() }
    pub fn current(&self)->PathBuf{self.folders.lock().unwrap()[0].clone()}
    pub fn writable(&self)->Res<PathBuf>{
        let p=self.current();
        if p==self.default {
            fs::create_dir_all(&p).map_err(|_|other("Cannot open the default recordings folder."))?;
        } else if !fs::symlink_metadata(&p).is_ok_and(|f|f.is_dir()) {
            return Err(other("Recording drive unavailable. Reconnect it or change Settings → Recording."));
        }
        Ok(p)
    }
    pub fn find(&self,name:&str)->Option<PathBuf>{
        if !crate::app::clip_name(name) {return None}
        self.all().iter().map(|dir|dir.join(name)).find(|p|fs::symlink_metadata(p).is_ok_and(|m|m.is_file()))
    }
    // Health checks only need the active drive. Avoid enumerating other
    // volumes (including Android storage providers) on each sample.
    pub(crate) fn capacity(&self)->(bool,Option<u64>){
        let active=self.current();
        let info=if active==self.default && !active.exists() {active.parent().unwrap_or(&active)} else {&active};
        let free=crate::decode::free_space(info);
        (info.is_dir(),(free!=u64::MAX).then_some(free))
    }
    pub fn describe(&self)->Value{
        let active=self.current();
        let (available,free)=self.capacity();
        json!({"path":active,"default":active==self.default,"previous":self.all().len()-1,
            "free":free,"available":available,
            "desktop":cfg!(windows),"roots":roots()})
    }
    pub fn prepare(&self,b:&Value)->Res<PathBuf>{
        let folder=if b["default"]==true {self.default.clone()} else {
            #[cfg(windows)]
            let parent={
                let raw=b["path"].as_str().unwrap_or("").trim();
                let p=PathBuf::from(raw);
                if !p.is_absolute() || !p.is_dir() {return Err(bad("Choose an existing folder with a full path."))}
                p
            };
            #[cfg(not(windows))]
            let parent={
                let raw=b["path"].as_str().unwrap_or("");
                let mut p=roots().into_iter().find(|p|p==std::path::Path::new(raw)).ok_or_else(||bad("Choose an available device storage location."))?;
                let sub=b["subfolder"].as_str().unwrap_or("").trim();
                if !sub.is_empty(){
                    if sub.len()>80 || sub.starts_with('.') || sub.contains(['/', '\\', '\0']) {return Err(bad("Choose a folder name without slashes or leading dots."))}
                    p.push(sub);
                    if !p.exists(){fs::create_dir(&p).map_err(|_|bad("Cannot create that folder."))?;}
                    if !fs::symlink_metadata(&p).is_ok_and(|m|m.is_dir()) {return Err(bad("Choose a different folder."))}
                }
                p
            };
            if parent==self.default || parent.ends_with(DIRECTORY) {parent} else {parent.join(DIRECTORY)}
        };
        let failed=|_:std::io::Error|bad("Cannot write to this folder. Check permissions and disk space.");
        if !folder.exists(){fs::create_dir(&folder).map_err(failed)?}
        if !fs::symlink_metadata(&folder).is_ok_and(|f|f.is_dir()){return Err(bad("Choose a regular recordings folder."))}
        let probe=folder.join(format!(".camviewer-{}",hex(&random::<8>())));
        let mut f=fs::File::create_new(&probe).map_err(failed)?;
        let result=f.write_all(b"CamViewer").and_then(|_|f.sync_all());
        drop(f);
        fs::remove_file(probe).and(result).map_err(failed)?;
        Ok(folder)
    }
    pub fn select(&self,folder:PathBuf,save:impl FnOnce(Value)->Res<()>)->Res<()>{
        let mut folders=self.folders.lock().unwrap();
        let mut next=folders.clone();
        next.retain(|p|*p!=folder);
        next.insert(0,folder);
        // The default directory belongs to this installation, even after a move.
        let saved:Vec<_>=next.iter().map(|p|if *p==self.default {""} else {p.to_str().unwrap_or("")}).collect();
        save(json!(saved))?;
        *folders=next;
        Ok(())
    }
}
#[cfg(target_os="android")]
fn roots()->Vec<PathBuf> {crate::android::recording_roots()}
#[cfg(not(target_os="android"))]
fn roots()->Vec<PathBuf> {vec![]}

#[cfg(all(test,windows))]
mod tests {
    use super::*;
    #[test]
    fn switch_drives_preserves_clips_and_handles_disconnects(){
        let root=std::env::temp_dir().join(format!("cv-locations-{}",hex(&random::<5>())));
        let default=root.join("recordings");
        fs::create_dir_all(&default).unwrap();
        let storage=Storage::new(default.clone(),None);
        let name="motion_2026-01-02_12-05-57_012345.mp4";
        fs::write(default.join(name),b"unchanged").unwrap();
        assert!(storage.prepare(&json!({"path":".."})).is_err());
        let custom=storage.prepare(&json!({"path":root})).unwrap();
        assert_eq!(custom,root.join(DIRECTORY));
        assert!(storage.select(custom.clone(), |_|Err(bad("write failed"))).is_err());
        assert_eq!(storage.current(),default);
        let mut saved=Value::Null;
        storage.select(custom.clone(),|s|{saved=s;Ok(())}).unwrap();
        assert_eq!(storage.writable().unwrap(),custom);
        let restored=Storage::new(default.clone(),Some(&saved));
        assert_eq!(restored.writable().unwrap(),custom);
        assert_eq!(restored.find(name).unwrap(),default.join(name));
        assert!(restored.find("../config.json").is_none());
        fs::remove_dir(&custom).unwrap();
        assert!(restored.writable().is_err());
        restored.select(default.clone(),|s|{saved=s;Ok(())}).unwrap();
        let back=Storage::new(default.clone(),Some(&saved));
        assert_eq!(back.current(),default);
        assert_eq!(fs::read(back.find(name).unwrap()).unwrap(),b"unchanged");
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(windows)]
pub static OWNER:std::sync::OnceLock<isize>=std::sync::OnceLock::new();
#[cfg(windows)]
pub fn browse()->Res<Value>{
    pick(false).map(|path|json!({"path":path}))
}
#[cfg(windows)]
pub fn pick(drive:bool)->Res<Option<String>>{
    use windows::{core::*,Win32::{Foundation::{HWND,ERROR_CANCELLED},System::Com::*,UI::Shell::*}};
    unsafe fn choose(drive:bool)->windows::core::Result<Option<String>>{
        let dialog:IFileOpenDialog=CoCreateInstance(&FileOpenDialog,None,CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_DONTADDTORECENT)?;
        dialog.SetTitle(if drive {w!("Save to Google Drive — choose a folder in My Drive")}else{w!("Choose a location for CamViewer Recordings")})?;
        if let Err(e)=dialog.Show(OWNER.get().map(|&h|HWND(h as _))){
            if e.code()==HRESULT::from_win32(ERROR_CANCELLED.0){return Ok(None)}
            return Err(e)
        }
        let path=dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text=path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(text?))
    }
    // The request thread owns the dialog. The WebView event loop remains free.
    unsafe{
        CoInitializeEx(None,COINIT_APARTMENTTHREADED).ok().map_err(|_|other("Folder browser unavailable. Enter a path instead."))?;
        let result=choose(drive);
        CoUninitialize();
        result.map_err(|_|other("Cannot open the folder browser."))
    }
}

// The native folder picker supplies the destination, never a path from the page.
// create_new preserves an existing copy even when two exports race.
#[cfg(windows)]
pub fn export_video(folder:&std::path::Path,name:&str,bytes:u64,copy:impl FnOnce(&mut fs::File)->Res<()>)->Res<String>{
    let Some(stem)=name.strip_suffix(".mp4").filter(|s|!s.is_empty() &&
        s.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'_' || b==b'-')) else{return Err(bad("Invalid video name."))};
    if bytes==0 {return Err(other("The recording is empty."))}
    for i in 0..1000{
        let file=if i==0 {name.to_owned()}else{format!("{stem} ({i}).mp4")};
        let dest=folder.join(&file);
        let mut out=match fs::File::create_new(&dest){
            Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
            Err(_)=>return Err(other("Cannot create the video. Choose a writable Google Drive folder.")),
        };
        let result=copy(&mut out).and_then(|_|{
            out.flush()?;
            if out.metadata()?.len()!=bytes{return Err(other("The recording copy was incomplete."))}
            Ok(file)
        });
        drop(out);
        if result.is_err(){let _=fs::remove_file(dest);}
        return result
    }
    Err(other("Too many copies of this recording in this folder."))
}

#[cfg(windows)]
#[test]
fn drive_export_preserves_existing_and_cleans_incomplete_copy(){
    let dir=std::env::temp_dir().join(format!("cam-export-{}",hex(&random::<10>())));
    fs::create_dir(&dir).unwrap();
    let save=|name:&str,size|export_video(&dir,name,size,|f|{f.write_all(b"clip")?;Ok(())});
    fs::write(dir.join("rec.mp4"),b"original").unwrap();
    let file=save("rec.mp4",4).unwrap();
    assert_eq!(fs::read(dir.join("rec.mp4")).unwrap(),b"original");
    assert_eq!(fs::read(dir.join(file)).unwrap(),b"clip");
    assert!(save("../other.mp4",4).is_err());
    assert!(save("broken.mp4",8).is_err());
    assert!(!dir.join("broken.mp4").exists());
    fs::remove_dir_all(dir).unwrap();
}
