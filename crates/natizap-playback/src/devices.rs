//! The microphones, speakers and cameras a call can use, and which of them
//! it does. Listing them probes the system, which can take a while: do it
//! off the UI thread.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait as _, HostTrait as _};

/// A device to choose: what stays the same across runs, to keep the choice
/// by, and the name it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// What identifies the device across runs.
    pub key: String,
    /// What the device is called.
    pub name: String,
}

/// The devices a call uses; `None` is the system's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallDevices {
    /// The microphone, by its [`Device::key`].
    pub microphone: Option<String>,
    /// The speaker or headset, by its [`Device::key`].
    pub speaker: Option<String>,
    /// The camera, by its [`Device::key`].
    pub camera: Option<String>,
}

/// The microphones there are now.
#[must_use]
pub fn microphones() -> Vec<Device> {
    cpal::default_host().input_devices().map_or_else(
        |_| Vec::new(),
        |devices| {
            devices
                .filter_map(|device| described(&device))
                .filter(|device| !is_monitor(&device.key))
                .collect()
        },
    )
}

/// Whether the input `key` names is a sound server's monitor: what a
/// speaker plays, offered as an input, which hears nobody.
fn is_monitor(key: &str) -> bool {
    // PulseAudio, and PipeWire speaking its protocol, name a sink's monitor
    // source after the sink with this ending.
    key.ends_with(".monitor")
}

/// The speakers and headsets there are now.
#[must_use]
pub fn speakers() -> Vec<Device> {
    cpal::default_host().output_devices().map_or_else(
        |_| Vec::new(),
        |devices| devices.filter_map(|device| described(&device)).collect(),
    )
}

/// The cameras there are now.
#[must_use]
pub fn cameras() -> Vec<Device> {
    if cfg!(target_os = "windows") {
        // PnP cameras first, by the name DirectShow opens them by:
        // `video=0` names no DirectShow device and never opens.
        windows_cameras().unwrap_or_default()
    } else if cfg!(target_os = "linux") {
        v4l2_cameras()
    } else {
        // FFmpeg's inputs on the other systems open the first camera by
        // number; telling them apart needs the system's own listing.
        vec![Device {
            key: default_camera().to_owned(),
            name: "Camera".to_owned(),
        }]
    }
}

/// The device FFmpeg opens when no camera was chosen.
pub(crate) fn default_camera() -> &'static str {
    if cfg!(target_os = "macos") {
        "0"
    } else if cfg!(target_os = "windows") {
        "video=0"
    } else {
        "/dev/video0"
    }
}

/// The camera to open for `chosen`: the chosen one exactly, never a
/// stand-in when it is busy or gone, and with no choice the first
/// ordinary camera Windows lists — never an infrared or virtual one
/// silently, since either shows the other end something the user did
/// not pick. Picking one by name in the settings still opens it.
/// Elsewhere the chosen device, or the platform's default.
///
/// # Errors
///
/// Fails when no camera can be named: listing them failed, Windows
/// lists none, or it lists only infrared and virtual ones.
pub(crate) fn camera_to_open(chosen: Option<&str>) -> Result<String, String> {
    if !cfg!(target_os = "windows") {
        return Ok(chosen.unwrap_or_else(|| default_camera()).to_owned());
    }
    // `video=0` is the old placeholder for the default; it names no
    // DirectShow device and never opens.
    if let Some(chosen) = chosen.filter(|chosen| *chosen != "video=0") {
        return Ok(chosen.to_owned());
    }
    let listed = windows_cameras()?;
    if listed.is_empty() {
        return Err(
            "Windows lists no camera. Check Settings > Privacy & security > Camera: \
             camera access on, and desktop apps allowed to use it"
                .to_owned(),
        );
    }
    listed
        .iter()
        .find(|camera| !is_infrared_or_virtual(&camera.name))
        .map(|camera| camera.key.clone())
        .ok_or_else(|| {
            "Windows lists only infrared or virtual cameras. Choose one by name \
             in Settings > Calls > Camera if that is the one to use"
                .to_owned()
        })
}

/// Whether `name` is an infrared (Windows Hello) or virtual camera:
/// fine when picked by name, never a silent stand-in for a real one.
fn is_infrared_or_virtual(name: &str) -> bool {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    // Whole words only, and phrases as consecutive words: a mark
    // inside another word names nothing ("ndi" in "Indigo" is a
    // real camera, not an NDI feed).
    const WORDS: &[&str] = &[
        "ir", "infrared", "virtual", "obs", "manycam", "xsplit", "droidcam", "iriun", "epoccam",
        "ndi",
    ];
    const PHRASES: &[&[&str]] = &[&["windows", "hello"], &["snap", "camera"]];
    words.iter().any(|word| WORDS.contains(word))
        || PHRASES
            .iter()
            .any(|phrase| words.windows(phrase.len()).any(|window| window == *phrase))
}

/// The marker the Windows listing prints before the names, so an
/// answer without it is a failed listing, not an empty one.
#[cfg(any(target_os = "windows", test))]
const LISTED_MARKER: &str = "__YAYACHATS_CAMERAS_LISTED__";

/// How long a Windows camera listing is trusted: listing runs
/// PowerShell and asks PnP, which can take seconds, and it stood
/// in front of every camera open with no device chosen. A minute
/// covers toggling within a call; a failed open forgets it at
/// once (see [`forget_windows_cameras`]).
const LISTING_TRUSTED: Duration = Duration::from_secs(60);

static WINDOWS_CAMERAS: Mutex<Option<(Instant, Vec<Device>)>> = Mutex::new(None);

/// Windows' cameras, from the listing of the last minute when
/// there is one.
fn windows_cameras() -> Result<Vec<Device>, String> {
    let cached = WINDOWS_CAMERAS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .filter(|(listed, _)| listed.elapsed() < LISTING_TRUSTED)
        .map(|(_, cameras)| cameras.clone());
    if let Some(cameras) = cached {
        return Ok(cameras);
    }
    let cameras = list_windows_cameras()?;
    *WINDOWS_CAMERAS
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), cameras.clone()));
    Ok(cameras)
}

/// Forgets the cached Windows camera listing: the camera it named
/// would not open, so the next open asks Windows afresh.
pub(crate) fn forget_windows_cameras() {
    *WINDOWS_CAMERAS
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
}

/// The cameras Windows has, by the name DirectShow opens them by
/// (`video=<name>`). DirectShow's own registry category gives that
/// exact name, where a PnP `FriendlyName` can differ from what
/// FFmpeg must be given. PnP says which cameras are present now, so
/// they come first, as before; DirectShow names PnP does not have
/// follow. That category mostly holds virtual cameras, so it must
/// never replace the real ones: intersecting the two hid a real
/// camera whenever its two names differed. Asked of Windows
/// itself, off the UI thread by the caller.
#[cfg(target_os = "windows")]
fn list_windows_cameras() -> Result<Vec<Device>, String> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // OutputEncoding UTF-8, or a name with non-ASCII letters comes
    // back in the console code page and garbles.
    let script = format!(
        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
         $OutputEncoding=[System.Text.Encoding]::UTF8; \
         $dshow=@(); \
         $key='Registry::HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\CLSID\\{{860BB310-5D01-11d0-BD3B-00A0C91F26C9}}\\Instance'; \
         if (Test-Path $key) {{ \
           $dshow=@(Get-ChildItem $key -ErrorAction Stop | ForEach-Object {{ \
             (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).FriendlyName \
           }} | Where-Object {{ $_ }}) \
         }}; \
         $present=@(); \
         $pnp=[bool](Get-Command Get-PnpDevice -ErrorAction SilentlyContinue); \
         if ($pnp) {{ \
           $present=@(Get-PnpDevice -Class Camera -Status OK -ErrorAction SilentlyContinue | \
             Select-Object -ExpandProperty FriendlyName); \
           $present+=@(Get-PnpDevice -Class Image -Status OK -ErrorAction SilentlyContinue | \
             Select-Object -ExpandProperty FriendlyName) \
         }}; \
         $names=@($present) + @($dshow | Where-Object {{ $present -notcontains $_ }}); \
         if ($names.Count -eq 0 -and -not $pnp) {{ \
           throw 'Get-PnpDevice is not available to list cameras' \
         }}; \
         '{LISTED_MARKER}'; \
         $names | Select-Object -Unique"
    );
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("could not list cameras: PowerShell did not run ({error})"))?;
    if !output.status.success() {
        let why = decode_windows_output(&output.stderr);
        let why = why.trim();
        return Err(if why.is_empty() {
            format!(
                "could not list cameras: PowerShell failed ({})",
                output.status
            )
        } else {
            format!("could not list cameras: {why}")
        });
    }
    parse_windows_cameras(&decode_windows_output(&output.stdout))
}

#[cfg(not(target_os = "windows"))]
fn list_windows_cameras() -> Result<Vec<Device>, String> {
    Ok(Vec::new())
}

/// The names in a Windows listing: the marker first, then one name a
/// line. No marker means the listing itself failed.
#[cfg(any(target_os = "windows", test))]
fn parse_windows_cameras(text: &str) -> Result<Vec<Device>, String> {
    let mut lines = text.lines().map(str::trim);
    if lines.next() != Some(LISTED_MARKER) {
        return Err("could not list cameras: Windows gave no camera list".to_owned());
    }
    let mut names: Vec<String> = Vec::new();
    for name in lines {
        if !name.is_empty() && !names.iter().any(|seen| seen == name) {
            names.push(name.to_owned());
        }
    }
    Ok(names
        .into_iter()
        .map(|name| Device {
            key: format!("video={name}"),
            name,
        })
        .collect())
}

/// PowerShell's output as text: UTF-8 as the script asks for, and
/// UTF-16 when that is what came back anyway (a byte-order mark, or
/// the NUL beside every ASCII letter), so non-ASCII names survive
/// either way instead of garbling.
#[cfg(any(target_os = "windows", test))]
fn decode_windows_output(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], little: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| {
                if little {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    let nul_odd = bytes
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|byte| **byte == 0)
        .count();
    if bytes.len() > 1 && nul_odd * 2 > bytes.len() / 2 {
        return utf16(bytes, true);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// The microphone `key` names, else the default one.
pub(crate) fn microphone(key: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    key.and_then(|key| {
        host.input_devices()
            .ok()?
            .find(|device| id(device).as_deref() == Some(key))
    })
    .or_else(|| {
        let default = host.default_input_device()?;
        Some(specific(default, host.input_devices().ok()))
    })
}

/// The speaker `key` names, else the default one.
pub(crate) fn speaker(key: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    key.and_then(|key| {
        host.output_devices()
            .ok()?
            .find(|device| id(device).as_deref() == Some(key))
    })
    .or_else(|| {
        let default = host.default_output_device()?;
        Some(specific(default, host.output_devices().ok()))
    })
}

/// `default` as the enumerated device it names, on Windows: cpal's
/// default-device handle activates its audio client asynchronously,
/// and once a device-change notification has left one of Windows'
/// own pool threads in a single-threaded COM apartment, that
/// activation fails for the rest of the process with
/// RPC_E_CHANGED_MODE ("Cannot change thread mode after it is set") —
/// a call then fails to open its sound at all. The enumerated device
/// activates directly and never registers the monitor whose
/// callbacks poison the pool. The cost: a stream no longer follows
/// the system default changing under it; it stays on the endpoint
/// that was default when it opened. Elsewhere the default handle is
/// kept as it was.
fn specific(
    default: cpal::Device,
    enumerated: Option<impl Iterator<Item = cpal::Device>>,
) -> cpal::Device {
    if !cfg!(target_os = "windows") {
        return default;
    }
    let Some(wanted) = id(&default) else {
        return default;
    };
    enumerated
        .and_then(|devices| {
            devices
                .into_iter()
                .find(|device| id(device).as_deref() == Some(&wanted))
        })
        .unwrap_or(default)
}

fn id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

fn described(device: &cpal::Device) -> Option<Device> {
    Some(Device {
        key: id(device)?,
        name: device.description().ok()?.name().to_owned(),
    })
}

/// The video devices that capture pictures: a camera also shows up as a
/// node for its metadata, which the kernel numbers after its first.
fn v4l2_cameras() -> Vec<Device> {
    let Ok(nodes) = std::fs::read_dir("/sys/class/video4linux") else {
        return Vec::new();
    };
    let mut cameras: Vec<Device> = nodes
        .filter_map(Result::ok)
        .filter(|node| read(&node.path().join("index")).as_deref() == Some("0"))
        .filter_map(|node| {
            let name = read(&node.path().join("name"))?;
            let file = node.file_name().into_string().ok()?;
            Some(Device {
                key: format!("/dev/{file}"),
                name,
            })
        })
        .collect();
    cameras.sort_by(|a, b| a.key.cmp(&b.key));
    cameras
}

fn read(path: &std::path::Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::is_monitor;

    #[test]
    fn a_speakers_monitor_is_no_microphone() {
        assert!(is_monitor(
            "pulseaudio:alsa_output.pci-0000_10_00.6.analog-stereo.monitor"
        ));
        assert!(!is_monitor(
            "pulseaudio:alsa_input.usb-fifine_Microphone-00.mono-fallback"
        ));
    }
}
