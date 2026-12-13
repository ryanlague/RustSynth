//! Shared JSON directory conventions. Only the UI and startup code touch disk.
use serde::{Serialize,de::DeserializeOwned};
use std::path::{Path,PathBuf};

pub const SOUNDS:&str="data/sounds";
pub const KITS:&str="data/drum_kits";
pub const CHARACTERS:&str="data/characters";
pub const BANDS:&str="data/bands";
pub const MIXERS:&str="data/mixers";

pub fn directory(dir:&str)->PathBuf {
    // Cargo runs each crate's tests from its own package directory.
    if dir.starts_with("data/") && !Path::new("data").exists() && Path::new("../Cargo.toml").is_file() {
        Path::new("..").join(dir)
    } else {PathBuf::from(dir)}
}

pub fn filename(name:&str)->Result<String,String>{
    let slug=name.to_lowercase().chars().map(|c|if c.is_alphanumeric(){c}else{'_'}).collect::<String>();
    if name.is_empty() || name.trim()!=name || name.len()>64 || name.chars().any(char::is_control) || !slug.chars().any(char::is_alphanumeric) {
        return Err("Use a name of 1–64 bytes containing a letter or number".into());
    }
    Ok(format!("{slug}.json"))
}

pub fn read<T:DeserializeOwned>(dir:&str) -> Result<Vec<T>,String>{
    let dir=directory(dir);
    let entries=match std::fs::read_dir(&dir){
        Ok(e)=>e,
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(Vec::new()),
        Err(e)=>return Err(format!("{}: {e}",dir.display())),
    };
    let mut paths=Vec::new();
    for entry in entries {
        let path=entry.map_err(|e|e.to_string())?.path();
        if path.extension().is_some_and(|ext|ext=="json"){paths.push(path);}
    }
    paths.sort();
    paths.into_iter().map(|path|{
        let data=std::fs::read(&path).map_err(|e|format!("{}: {e}",path.display()))?;
        let value:serde_json::Value=serde_json::from_slice(&data).map_err(|e|format!("{}: {e}",path.display()))?;
        let name=value["name"].as_str().ok_or_else(||format!("{} needs a name",path.display()))?;
        let expected=filename(name)?;
        if path.file_name()!=Some(expected.as_ref()){
            return Err(format!("{} should be named {expected}",path.display()));
        }
        serde_json::from_value(value).map_err(|e|format!("{}: {e}",path.display()))
    }).collect()
}

pub fn save(dir:&str,name:&str,item:&impl Serialize)->Result<(),String>{
    let path=directory(dir).join(filename(name)?);
    if path.exists(){
        let existing:serde_json::Value=serde_json::from_slice(&std::fs::read(&path).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
        if existing["name"]!=name {return Err(format!("Another item already uses {}",path.display()));}
    }
    let mut bytes=serde_json::to_vec_pretty(item).map_err(|e|e.to_string())?;
    bytes.push(b'\n');
    crate::song::write_json_file(path.to_str().ok_or("Invalid file path")?,&bytes)
}
