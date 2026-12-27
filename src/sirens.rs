//! Local siren library. The preview and camera speaker use identical 8 kHz mono samples.
use crate::util::*;
use serde_json::{json,Value};
use std::{fs,io::Write,path::Path};

pub const DEFAULT:&str="camera";
const RATE:usize=8000;
const MAX:usize=RATE*15;
const VEHICLE_ID:&str="vehicle-watch";
const VEHICLE_NAME:&str="Urdu · موٹر سائیکلیں اور گاڑیاں";
// Mono signed 16-bit little-endian at the camera's 8 kHz sample rate.
const VEHICLE_PCM:&[u8]=include_bytes!("../assets/vehicle-watch-ur.pcm");
const PRESETS:[(&str,&str,&str,usize);5]=[
    ("sweep","Slow wail","Long rising and falling sweep",3200),
    ("two","Two-tone","Alternating low and high pulses",2400),
    ("yelp","Rapid yelp","Short, fast sweeps",1800),
    ("beacon","Triple pulse","Three short warning beeps, then a pause",2000),
    ("rise","Rising alert","Two upward sweeps with a short rest",2600),
];

fn effect(id:&str,ms:usize)->Vec<i16>{
    let mut phase=0.0f64;
    (0..ms*8).map(|i|{
        let t=i as f64/RATE as f64;
        let (hz,age,length)=match id {
            "sweep"=>(590.+680.*(1.-(t/1.6-1.).abs()),t,3.2),
            "two"=>(if t%0.8<0.4{680.}else{1020.},t%0.4,0.39),
            "yelp"=>(620.+820.*(1.-(t%0.30/0.15-1.).abs()),t,1.8),
            "beacon"=>(1060.,if t<1.05{t%0.35}else{1.},0.21),
            "rise"=>(480.+780.*(t%1.3),t%1.3,1.0),
            _=>unreachable!(),
        };
        // Keep phase continuous, with short ramps to avoid clicks at every edge.
        phase+=std::f64::consts::TAU*hz/RATE as f64;
        let envelope=(age.min(length-age)*100.).clamp(0.,1.);
        (phase.sin()*envelope*12500.) as i16
    }).collect()
}
fn custom(id:&str)->bool { id.len()==16 && id.bytes().all(|b|b.is_ascii_hexdigit()) }
fn bytes(data:&Value)->Res<Vec<u8>> {
    let raw=data.as_str().filter(|s|s.len()<=MAX*3).and_then(unb64)
        .filter(|d|d.len()%2==0 && (RATE..=MAX*2).contains(&d.len()))
        .ok_or_else(||bad("Record between 0.5 and 15 seconds."))?;
    if !raw.chunks_exact(2).any(|p|i16::from_le_bytes([p[0],p[1]]).unsigned_abs()>48) {
        return Err(bad("No sound detected. Check your microphone and try again."))
    }
    Ok(raw)
}
fn read(dir:&Path,id:&str)->Res<Value>{
    if !custom(id){return Err(bad("Unknown siren."))}
    let p=dir.join("sirens").join(format!("{id}.json"));
    fs::symlink_metadata(&p).ok().filter(|m|m.is_file() && m.len()<400000)
        .and_then(|_|fs::read(p).ok()).and_then(|b|serde_json::from_slice(&b).ok())
        .ok_or_else(||bad("Saved siren unavailable. Choose a different sound."))
}
pub fn list<'a>(dir:&Path,mut selected:&'a str)->(Vec<Value>,&'a str){
    let mut choices=vec![json!({"id":DEFAULT,"name":"Camera default","detail":"Built-in camera siren"})];
    choices.extend(PRESETS.iter().map(|(id,name,detail,ms)|json!({"id":id,"name":name,"detail":detail,"ms":ms})));
    choices.push(json!({"id":VEHICLE_ID,"name":VEHICLE_NAME,"detail":"Parked vehicles under camera surveillance",
                        "ms":VEHICLE_PCM.len()*1000/(2*RATE)}));
    let mut voices=vec![];
    for file in fs::read_dir(dir.join("sirens")).into_iter().flatten().flatten(){
        let file=file.file_name();
        let Some(id)=file.to_str().and_then(|f|f.strip_suffix(".json")) else {continue};
        if let Ok(v)=read(dir,id) {
            // Some profiles already have this exact recording. Keep their files and
            // saved selections intact while showing a single preset in the picker.
            if v["name"]==VEHICLE_NAME && bytes(&v["pcm"]).is_ok_and(|raw|raw==VEHICLE_PCM) {
                if selected==id {selected=VEHICLE_ID}
                continue;
            }
            voices.push(json!({"id":id,"name":v["name"],"ms":v["ms"],"detail":"Voice recording","custom":true}));
        }
    }
    voices.sort_by_key(|v|v["name"].as_str().unwrap_or("").to_lowercase());
    choices.extend(voices);
    (choices,selected)
}
pub fn save(dir:&Path,b:&Value)->Res<String>{
    let name=b["name"].as_str().unwrap_or("").trim();
    if name.is_empty() || name.chars().count()>40 || name.chars().any(char::is_control){return Err(bad("Choose a name up to 40 characters."))}
    if list(dir,DEFAULT).0.iter().any(|v|v["name"].as_str().is_some_and(|n|n.to_lowercase()==name.to_lowercase())) {return Err(bad("Choose a different name. This one is already in use."))}
    let raw=bytes(&b["pcm"])?;
    let id=hex(&random::<8>());
    let folder=dir.join("sirens");
    let path=folder.join(format!("{id}.json"));
    let failed=|_|other("Cannot save voice recording. Check storage space.");
    fs::create_dir_all(&folder).map_err(failed)?;
    let mut file=fs::File::create_new(&path).map_err(failed)?;
    let text=json!({"name":name,"ms":raw.len()/16,"pcm":b["pcm"]}).to_string();
    let written=file.write_all(text.as_bytes()).and_then(|_|file.sync_all());
    drop(file);
    if let Err(e)=written {let _=fs::remove_file(path);return Err(failed(e))}
    Ok(id)
}
pub fn remove(dir:&Path,id:&str)->Res<()>{
    if !custom(id){return Err(bad("Only voice recordings can be deleted."))}
    fs::remove_file(dir.join("sirens").join(format!("{id}.json"))).map_err(|_|bad("Cannot remove this recording."))
}
pub fn samples(dir:&Path,id:&str)->Res<Option<Vec<i16>>>{
    if id==DEFAULT {return Ok(None)}
    if let Some((_,_,_,ms))=PRESETS.iter().find(|p|p.0==id){return Ok(Some(effect(id,*ms)))}
    if id==VEHICLE_ID {return Ok(Some(voice(VEHICLE_PCM)))}
    Ok(Some(voice(&bytes(&read(dir,id)?["pcm"])?)))
}
fn voice(raw:&[u8])->Vec<i16>{
    let mut audio:Vec<_>=raw.chunks_exact(2).map(|p|i16::from_le_bytes([p[0],p[1]])).collect();
    audio.resize(audio.len()+RATE/2,0);
    audio
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn five_distinct_bounded_alarms(){
        let mut unique=std::collections::HashSet::new();
        assert!(samples(Path::new("."),DEFAULT).unwrap().is_none());
        for (id,_,_,ms) in PRESETS {
            let pcm=samples(Path::new("."),id).unwrap().unwrap();
            assert_eq!(pcm.len(),ms*8);
            assert!(pcm.iter().all(|x|x.unsigned_abs()<=12500));
            assert!(pcm.iter().any(|x|*x>11000));
            assert!(unique.insert(pcm));
        }
    }
    #[test]
    fn vehicle_warning_is_built_in_and_recognizes_the_original_recording(){
        let dir=std::env::temp_dir().join(hex(&random::<8>()));
        let (library,selected)=list(&dir,DEFAULT);
        assert_eq!(selected,DEFAULT);
        let warning=library.iter().find(|v|v["id"]==VEHICLE_ID).unwrap();
        assert_eq!(warning["ms"],8480);
        assert_eq!(warning["name"],VEHICLE_NAME);
        assert_ne!(warning["custom"],true);
        let pcm=samples(&dir,VEHICLE_ID).unwrap().unwrap();
        assert_eq!(pcm.len(),8480*8+RATE/2);
        assert!(pcm.iter().any(|s|s.unsigned_abs()>10000));
        assert!(pcm[8480*8..].iter().all(|s|*s==0));
        assert!(remove(&dir,VEHICLE_ID).is_err());

        let id=hex(&random::<8>());
        let folder=dir.join("sirens");
        fs::create_dir_all(&folder).unwrap();
        let path=folder.join(format!("{id}.json"));
        let file=json!({"name":VEHICLE_NAME,"ms":8480,"pcm":b64(VEHICLE_PCM)}).to_string();
        fs::write(&path,&file).unwrap();
        let (upgraded,selected)=list(&dir,&id);
        assert_eq!(selected,VEHICLE_ID);
        assert_eq!(upgraded,library);
        assert_eq!(list(&dir,"two").1,"two");
        assert_eq!(fs::read_to_string(&path).unwrap(),file);
        assert_eq!(samples(&dir,&id).unwrap().unwrap(),pcm);

        // A different clip with the same name must remain available.
        fs::write(&path,json!({"name":VEHICLE_NAME,"ms":500,"pcm":b64(&[1;8000])}).to_string()).unwrap();
        let (different,selected)=list(&dir,&id);
        assert_eq!(selected,id);
        assert!(different.iter().any(|v|v["id"]==id && v["custom"]==true));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn local_voice_round_trip(){
        let dir=std::env::temp_dir().join(hex(&random::<8>()));
        let ask=|pcm:&[u8]|json!({"name":"Gate","pcm":b64(pcm)});
        for size in [0,8000,8001,240002]{assert!(save(&dir,&ask(&vec![0;size])).is_err());}
        let body=ask(&[1,2].repeat(8000));
        let id=save(&dir,&body).unwrap();
        assert!(save(&dir,&body).is_err());
        assert_eq!(list(&dir,DEFAULT).0.last().unwrap()["name"],"Gate");
        let pcm=samples(&dir,&id).unwrap().unwrap();
        assert_eq!(&pcm[..8000],&vec![513;8000]);
        assert!(pcm[8000..].iter().all(|v|*v==0));
        assert!(samples(&dir,"../config").is_err());
        assert!(remove(&dir,"camera").is_err());
        remove(&dir,&id).unwrap();
        assert!(samples(&dir,&id).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
