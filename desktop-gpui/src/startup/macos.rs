use objc2_service_management::{SMAppService,SMAppServiceStatus as Status};

pub(super) fn status(change:Option<bool>)->Result<bool,String>{
    let executable=std::env::current_exe().map_err(|_|"Couldn’t locate Cloak.")?;
    if !executable.parent().is_some_and(|p|p.ends_with("Contents/MacOS")){
        return Err("Open the signed Cloak Dev T app to manage login items.".into());
    }
    // The signed main app registers itself. Its helpers never register.
    let app=unsafe{SMAppService::mainAppService()};
    let previous=unsafe{app.status()};
    if let Some(on)=change{
        if on && previous==Status::NotRegistered{
            unsafe{app.registerAndReturnError()}.map_err(|_|"Couldn’t add Cloak. Check Login Items in System Settings.")?;
        }else if !on && previous==Status::Enabled{
            unsafe{app.unregisterAndReturnError()}.map_err(|_|"Couldn’t remove Cloak. Check Login Items in System Settings.")?;
        }
    }
    match unsafe{app.status()}{
        Status::Enabled=>Ok(true),
        Status::NotRegistered=>Ok(false),
        Status::RequiresApproval=>Err("Review Cloak Dev T in System Settings › General › Login Items & Extensions, then retry.".into()),
        _=>Err("macOS couldn’t locate this login item. Open the signed app from Applications.".into()),
    }
}
