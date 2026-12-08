//! Master volume of the default speakers.

use std::sync::mpsc;
use std::thread;

use serde::Serialize;

#[derive(Clone, Serialize)]
pub struct Level {
    pub level: f32,
    pub muted: bool,
}

pub fn get() -> Result<Level, String> {
    run(|volume| unsafe {
        let level = volume
            .GetMasterVolumeLevelScalar()
            .map_err(|err| err.to_string())?;
        let muted = volume.GetMute().map_err(|err| err.to_string())?.as_bool();
        Ok(Level { level, muted })
    })
}

pub fn set(level: f32, muted: bool) -> Result<Level, String> {
    let level = level.clamp(0.0, 1.0);
    run(move |volume| unsafe {
        volume
            .SetMasterVolumeLevelScalar(level, std::ptr::null())
            .map_err(|err| err.to_string())?;
        volume
            .SetMute(muted, std::ptr::null())
            .map_err(|err| err.to_string())?;
        Ok(Level { level, muted })
    })
}

fn run<F>(work: F) -> Result<Level, String>
where
    F: FnOnce(&windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume) -> Result<Level, String>
        + Send
        + 'static,
{
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(on_endpoint(work));
    });
    rx.recv().unwrap_or_else(|err| Err(err.to_string()))
}

fn on_endpoint<F>(work: F) -> Result<Level, String>
where
    F: FnOnce(&windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume) -> Result<Level, String>,
{
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoInitializeEx, COINIT_MULTITHREADED};

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|err| err.to_string())?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|err| err.to_string())?;
        let volume: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|err| err.to_string())?;
        work(&volume)
    }
}
