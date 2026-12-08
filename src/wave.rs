//! Four-band levels from the speakers, so the bars follow the song
//! instead of bouncing on a fixed loop.
//!
//! This is a loopback tap of the default output: the same mix the user hears.

use std::thread;
use std::time::Duration;

use tauri::{AppHandle, Emitter};

const N: usize = 1024;

pub fn run(app: AppHandle) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    loop {
        if capture(&app).is_err() {
            let peak = output_peak();
            let level = if peak > 0.015 {
                (peak * 4.0).clamp(0.15, 1.0)
            } else {
                0.0
            };
            let _ = app.emit(
                "wave",
                vec![level * 0.7, level, level * 0.6, level * 0.4, peak],
            );
            thread::sleep(Duration::from_millis(80));
        }
    }
}

fn capture(app: &AppHandle) -> Result<(), String> {
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};

    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| e.to_string())?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| e.to_string())?;
        let fmt = client.GetMixFormat().map_err(|e| e.to_string())?;
        let spec = parse_format(fmt);
        let started = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            10_000_000,
            0,
            fmt,
            None,
        );
        CoTaskMemFree(Some(fmt.cast()));
        started.map_err(|e| e.to_string())?;
        let capture: IAudioCaptureClient = client.GetService().map_err(|e| e.to_string())?;
        let meter: windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| e.to_string())?;
        client.Start().map_err(|e| e.to_string())?;

        let mut mono = Vec::<f32>::with_capacity(N * 2);
        let mut shown = [0.12f32; 4];
        let mut loud = 0.02f32;
        let mut last_emit = std::time::Instant::now();
        loop {
            let meter_peak = meter.GetPeakValue().unwrap_or(0.0);
            let packet = capture.GetNextPacketSize().map_err(|e| e.to_string())?;
            if packet == 0 {
                if last_emit.elapsed() >= Duration::from_millis(80) {
                    emit_levels(app, &shown, meter_peak);
                    last_emit = std::time::Instant::now();
                }
                thread::sleep(Duration::from_millis(12));
                continue;
            }
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            capture
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                .map_err(|e| e.to_string())?;
            let silent = flags & 2 != 0 || data.is_null();
            if silent {
                mono.extend(std::iter::repeat_n(0.0, frames as usize));
            } else {
                mix_down(data, frames as usize, &spec, &mut mono);
            }
            capture
                .ReleaseBuffer(frames)
                .map_err(|e| e.to_string())?;
            if mono.len() < N {
                continue;
            }
            let start = mono.len() - N;
            let energy = band_energy(&mono[start..], spec.rate);
            mono.clear();
            let band_peak = energy.into_iter().fold(0.0f32, f32::max);
            loud = loud.max(band_peak) * 0.992;
            // One shared loudness, so a loud band stays tall and a quiet one stays short.
            // Different fall speeds keep the four bars from moving as a single block.
            let release = [0.22f32, 0.34, 0.48, 0.62];
            for i in 0..4 {
                let target = (energy[i] / loud.max(1e-4)).clamp(0.0, 1.0).powf(0.42);
                let follow = if target > shown[i] { 0.8 } else { release[i] };
                shown[i] += (target - shown[i]) * follow;
            }
            if meter_peak > 0.02 && shown.iter().copied().fold(0.0f32, f32::max) < 0.08 {
                let level = (meter_peak * 5.0).clamp(0.15, 1.0);
                shown = [level * 0.72, level, level * 0.58, level * 0.36];
            }
            emit_levels(app, &shown, meter_peak);
            last_emit = std::time::Instant::now();
        }
    }
}

fn output_peak() -> f32 {
    use windows::Win32::Media::Audio::{
        IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

    unsafe {
        let enumerator: IMMDeviceEnumerator =
            match CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) {
                Ok(enumerator) => enumerator,
                Err(_) => return 0.0,
            };
        let device = match enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
            Ok(device) => device,
            Err(_) => return 0.0,
        };
        let meter: IAudioMeterInformation = match device.Activate(CLSCTX_ALL, None) {
            Ok(meter) => meter,
            Err(_) => return 0.0,
        };
        meter.GetPeakValue().unwrap_or(0.0)
    }
}

fn emit_levels(app: &AppHandle, shown: &[f32; 4], peak: f32) {
    let mut payload = shown.to_vec();
    payload.push(peak);
    let _ = app.emit("wave", payload);
}

struct Spec {
    channels: usize,
    rate: u32,
    float: bool,
    bytes: usize,
}

fn parse_format(fmt: *mut windows::Win32::Media::Audio::WAVEFORMATEX) -> Spec {
    let header = unsafe { std::ptr::read_unaligned(fmt) };
    let mut is_float = header.wFormatTag == 3;
    let mut subtype = 0u32;
    if header.wFormatTag == 0xFFFE {
        let ext = unsafe {
            std::ptr::read_unaligned(fmt.cast::<windows::Win32::Media::Audio::WAVEFORMATEXTENSIBLE>())
        };
        subtype = ext.SubFormat.data1;
        // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT starts with data1 = 3.
        is_float = subtype == 3;
    }
    let bits = header.wBitsPerSample.max(16) as usize;
    Spec {
        channels: header.nChannels.max(1) as usize,
        rate: header.nSamplesPerSec.max(8_000),
        float: is_float,
        bytes: bits / 8,
    }
}

fn mix_down(data: *mut u8, frames: usize, spec: &Spec, out: &mut Vec<f32>) {
    let step = spec.channels * spec.bytes;
    for frame in 0..frames {
        let mut sum = 0.0f32;
        for ch in 0..spec.channels {
            let at = frame * step + ch * spec.bytes;
            sum += sample_at(data, at, spec);
        }
        out.push(sum / spec.channels as f32);
    }
}

fn sample_at(data: *mut u8, at: usize, spec: &Spec) -> f32 {
    unsafe {
        let p = data.add(at);
        if spec.float && spec.bytes >= 4 {
            p.cast::<f32>().read_unaligned()
        } else if spec.bytes >= 2 {
            p.cast::<i16>().read_unaligned() as f32 / 32768.0
        } else {
            0.0
        }
    }
}

/// Energy in bass, low-mid, high-mid, and treble.
fn band_energy(samples: &[f32], rate: u32) -> [f32; 4] {
    let mut re = [0.0f32; N];
    let mut im = [0.0f32; N];
    for i in 0..N {
        let window = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N - 1) as f32).cos();
        re[i] = samples[i] * window;
    }
    fft(&mut re, &mut im);
    let hz = rate as f32 / N as f32;
    let ranges = [(40.0, 140.0), (140.0, 450.0), (450.0, 1800.0), (1800.0, 6200.0)];
    let mut out = [0.0f32; 4];
    for (band, (lo, hi)) in ranges.iter().enumerate() {
        let start = ((*lo / hz).ceil() as usize).clamp(1, N / 2 - 1);
        let end = ((*hi / hz).floor() as usize).clamp(start, N / 2 - 1);
        let mut energy = 0.0f32;
        for bin in start..=end {
            energy += re[bin] * re[bin] + im[bin] * im[bin];
        }
        out[band] = (energy / (end - start + 1) as f32).sqrt();
    }
    out
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -std::f32::consts::TAU / len as f32;
        let (w_re, w_im) = (angle.cos(), angle.sin());
        let mut i = 0;
        while i < n {
            let mut cur_re = 1.0f32;
            let mut cur_im = 0.0f32;
            for k in 0..len / 2 {
                let a = i + k;
                let b = a + len / 2;
                let t_re = cur_re * re[b] - cur_im * im[b];
                let t_im = cur_re * im[b] + cur_im * re[b];
                re[b] = re[a] - t_re;
                im[b] = im[a] - t_im;
                re[a] += t_re;
                im[a] += t_im;
                let next_re = cur_re * w_re - cur_im * w_im;
                cur_im = cur_re * w_im + cur_im * w_re;
                cur_re = next_re;
            }
            i += len;
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::band_energy;

    fn tone(hz: f32) -> [f32; 1024] {
        let mut samples = [0.0f32; 1024];
        for (i, sample) in samples.iter_mut().enumerate() {
            *sample = (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin();
        }
        samples
    }

    #[test]
    fn a_low_note_is_louder_in_the_bass_bar() {
        let energy = band_energy(&tone(80.0), 48_000);
        assert!(energy[0] > energy[3] * 4.0, "{energy:?}");
    }

    #[test]
    fn a_high_note_is_louder_in_the_treble_bar() {
        let energy = band_energy(&tone(3000.0), 48_000);
        assert!(energy[3] > energy[0] * 4.0, "{energy:?}");
    }
}
