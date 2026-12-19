//! The connected monitors, with a stable id for each.
//!
//! Windows' `HMONITOR` handles are only valid until the display layout
//! changes, so settings that remember monitors (which ones show the bar) use
//! the monitor device's interface path (`\\?\DISPLAY#…`) instead, falling
//! back to the adapter's device name (`\\.\DISPLAY1`) when Windows gives no
//! interface path.

use std::mem::size_of;

use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::{LPARAM, RECT},
        Graphics::Gdi::{
            DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC,
            HMONITOR, MONITORINFO, MONITORINFOEXW,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY},
        },
    },
    core::{BOOL, PCWSTR},
};

/// One connected monitor, as the shell and Settings see it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    /// Stable id: the monitor device interface path (`\\?\DISPLAY#…`), or
    /// the adapter's device name (`\\.\DISPLAY1`) when there is none.
    pub id: String,
    /// Readable name (the monitor's device string), or the device name.
    pub name: String,
    /// Windows' adapter device name (`\\.\DISPLAY1`).
    pub device_name: String,
    /// Whether this is Windows' main monitor.
    pub primary: bool,
    /// Width in physical pixels.
    pub width: i32,
    /// Height in physical pixels.
    pub height: i32,
    /// Left edge in virtual-screen physical pixels.
    pub x: i32,
    /// Top edge in virtual-screen physical pixels.
    pub y: i32,
    /// Physical pixels per logical pixel (96 DPI = 1.0).
    pub scale: f32,
    /// The `HMONITOR` as an `isize`, for matching the shell's screens.
    #[serde(skip)]
    pub key: isize,
}

impl Monitor {
    /// The monitor's rectangle in physical virtual-screen pixels.
    #[must_use]
    pub fn rect(&self) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.x + self.width,
            bottom: self.y + self.height,
        }
    }
}

/// A NUL-terminated (or full) UTF-16 buffer as text.
fn wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// The monitor attached to the adapter named `device_name`: its stable
/// device interface path and readable device string, each when Windows
/// gives one.
fn device_for(device_name: &str) -> (Option<String>, Option<String>) {
    if device_name.is_empty() {
        return (None, None);
    }
    let name: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut device = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    // SAFETY: `name` is NUL-terminated and `device` declares its size.
    let found = unsafe {
        EnumDisplayDevicesW(
            PCWSTR(name.as_ptr()),
            0,
            &raw mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
    };
    if !found.as_bool() {
        return (None, None);
    }
    let id = wide(&device.DeviceID);
    let label = wide(&device.DeviceString);
    (
        (!id.trim().is_empty()).then_some(id),
        (!label.trim().is_empty()).then_some(label),
    )
}

/// Every connected monitor, in the order Windows enumerates them.
#[must_use]
pub fn list() -> Vec<Monitor> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the Vec passed to `EnumDisplayMonitors` below,
        // alive for the whole enumeration.
        let list = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` declares its full size and outlives the call.
        let found = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
        if found.as_bool() {
            let device_name = wide(&info.szDevice);
            let (device_id, device_label) = device_for(&device_name);
            let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
            // SAFETY: Valid out-pointers; on failure the 96 DPI default stays.
            let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
            let rect = info.monitorInfo.rcMonitor;
            list.push(Monitor {
                id: device_id.unwrap_or_else(|| device_name.clone()),
                name: device_label.unwrap_or_else(|| device_name.clone()),
                device_name,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                width: rect.right - rect.left,
                height: rect.bottom - rect.top,
                x: rect.left,
                y: rect.top,
                scale: dpi_x as f32 / 96.0,
                key: monitor.0 as isize,
            });
        }
        true.into()
    }
    let mut list: Vec<Monitor> = Vec::new();
    // SAFETY: The callback only appends to `list`, which outlives the call.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(each),
            LPARAM(std::ptr::from_mut(&mut list) as isize),
        );
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_stop_at_the_first_nul() {
        let text: Vec<u16> = "DELL U2720Q\0junk".encode_utf16().collect();
        assert_eq!(wide(&text), "DELL U2720Q");
        // A full buffer without a terminator is still read whole.
        let full: Vec<u16> = "abc".encode_utf16().collect();
        assert_eq!(wide(&full), "abc");
        assert_eq!(wide(&[]), "");
        let empty = Monitor {
            id: "id".into(),
            name: "name".into(),
            device_name: r"\\.\DISPLAY1".into(),
            primary: true,
            width: 1920,
            height: 1080,
            x: -1920,
            y: 0,
            scale: 1.0,
            key: 1,
        };
        let rect = empty.rect();
        assert_eq!(
            (rect.left, rect.top, rect.right, rect.bottom),
            (-1920, 0, 0, 1080)
        );
    }

    #[test]
    fn serializes_with_the_names_settings_expects() -> Result<(), serde_json::Error> {
        let monitor = Monitor {
            id: r"\\?\DISPLAY#DELA0BC#5&1&0#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}".into(),
            name: "DELL U2720Q".into(),
            device_name: r"\\.\DISPLAY1".into(),
            primary: true,
            width: 3840,
            height: 2160,
            x: -3840,
            y: 0,
            scale: 1.5,
            key: 42,
        };
        let value = serde_json::to_value(&monitor)?;
        assert_eq!(value["id"], monitor.id);
        assert_eq!(value["name"], "DELL U2720Q");
        assert_eq!(value["deviceName"], r"\\.\DISPLAY1");
        assert_eq!(value["primary"], serde_json::json!(true));
        assert_eq!(value["width"], 3840);
        assert_eq!(value["height"], 2160);
        assert_eq!(value["x"], -3840);
        assert_eq!(value["y"], 0);
        assert_eq!(value["scale"], 1.5);
        assert!(value.get("key").is_none());
        Ok(())
    }
}
