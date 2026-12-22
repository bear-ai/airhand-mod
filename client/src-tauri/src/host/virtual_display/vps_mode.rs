// VPS settings are written only by the installed agent, after the usual
// exclusive-control check. Never copy settings from an extension session.
use airhand_proto::session::VirtualDisplaySettings as Settings;
use winreg::{RegKey,enums::{HKEY_LOCAL_MACHINE,KEY_READ,KEY_WRITE}};
use super::device::RECORD;
pub(super) fn requested()->bool {
    std::env::args_os().any(|v| v=="--vps-display")
}
pub(super) fn load()->Settings {
    let fallback=Settings{width:5120,height:2880,scale:200,follow:false};
    let Ok(k)=RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(RECORD,KEY_READ) else{return fallback};
    let Ok(v)=k.get_value::<String,_>("OfficeV22") else{return fallback};
    let mut parts=v.split_whitespace();
    let s=Settings{
        width:parts.next().and_then(|x|x.parse().ok()).unwrap_or(0),
        height:parts.next().and_then(|x|x.parse().ok()).unwrap_or(0),
        scale:parts.next().and_then(|x|x.parse().ok()).unwrap_or(0),
        follow:false
    };
    if s.width>0 && s.valid(){s}else{fallback}
}
pub(super) fn remember(s:Settings){
    if !s.valid(){return;}
    if let Ok(k)=RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(RECORD,KEY_WRITE){
        let value=format!("{} {} {}",s.width,s.height,s.scale);
        if let Err(e)=k.set_value("OfficeV22",&value){tracing::warn!("VPS settings: {e}");}
    }
}
