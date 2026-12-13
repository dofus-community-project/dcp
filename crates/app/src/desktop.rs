//! Seeing the screen without weighing on the machine.
//!
//! Windows hands a copy of the desktop each time its picture changes, and keeps it on the
//! graphics card: reading a small part of it costs next to nothing, and nothing at all is done
//! while the screen stays the same. This is what lets the overlays react within a frame.
//!
//! The application's own overlay is left out of that copy, like any window that asks for it.

use std::time::Duration;

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_FLAG, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_ERROR_WAS_STILL_DRAWING,
    DXGI_OUTDUPL_FRAME_INFO,
};

use crate::game::Area;

/// The latest picture of one screen.
pub struct Desktop {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    /// The screen's place on the desktop.
    bounds: RECT,
    /// The latest picture, kept on the graphics card.
    latest: Option<ID3D11Texture2D>,
    /// A readable texture of the size last asked for.
    /// One texture readable from memory per size asked for: the same few areas are read over and over.
    reading: Vec<(u32, u32, ID3D11Texture2D)>,
}

impl Desktop {
    /// Starts following the screen that shows the point (x, y) of the desktop.
    pub fn following(x: i32, y: i32) -> Option<Self> {
        unsafe {
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)).ok()?;
            let (device, context) = (device?, context?);
            let adapter: IDXGIAdapter = device.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?;
            let mut index = 0;
            loop {
                let output = adapter.EnumOutputs(index).ok()?;
                index += 1;
                let bounds = output.GetDesc().ok()?.DesktopCoordinates;
                if x >= bounds.left && x < bounds.right && y >= bounds.top && y < bounds.bottom {
                    let duplication = output.cast::<IDXGIOutput1>().ok()?.DuplicateOutput(&device).ok()?;
                    return Some(Self { device, context, duplication, bounds, latest: None, reading: Vec::new() });
                }
            }
        }
    }

    /// Waits up to `patience` for the screen to change. Returns whether it did; `None` when
    /// the screen can no longer be followed (resolution change, secure desktop…) and has to be
    /// asked for again.
    ///
    /// Only `parts` of the new picture are kept (desktop coordinates), or all of it when none
    /// is given: keeping a whole screen many times a second is work for nothing when a few
    /// strips of it are read.
    pub fn refresh(&mut self, patience: Duration, parts: &[Area]) -> Option<bool> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            match self.duplication.AcquireNextFrame(patience.as_millis() as u32, &mut info, &mut resource) {
                Ok(()) => {
                    let frame: ID3D11Texture2D = resource?.cast().ok()?;
                    // A change of the mouse pointer alone comes with no new picture.
                    let pictured = info.LastPresentTime != 0;
                    if pictured {
                        let first = self.latest.is_none();
                        if first {
                            let mut description = D3D11_TEXTURE2D_DESC::default();
                            frame.GetDesc(&mut description);
                            description.Usage = D3D11_USAGE_DEFAULT;
                            description.BindFlags = 0;
                            description.CPUAccessFlags = 0;
                            description.MiscFlags = 0;
                            let mut kept = None;
                            self.device.CreateTexture2D(&description, None, Some(&mut kept)).ok()?;
                            self.latest = kept;
                        }
                        let latest = self.latest.as_ref()?;
                        if first || parts.is_empty() {
                            self.context.CopyResource(latest, &frame);
                        }
                        let (width, height) = (self.bounds.right - self.bounds.left, self.bounds.bottom - self.bounds.top);
                        for part in parts.iter().filter(|_| !first) {
                            let (left, top) = ((part.x - self.bounds.left).max(0), (part.y - self.bounds.top).max(0));
                            let (right, bottom) = ((part.x - self.bounds.left + part.width as i32).min(width), (part.y - self.bounds.top + part.height as i32).min(height));
                            if right > left && bottom > top {
                                let kept = D3D11_BOX { left: left as u32, top: top as u32, front: 0, right: right as u32, bottom: bottom as u32, back: 1 };
                                self.context.CopySubresourceRegion(latest, 0, left as u32, top as u32, 0, &frame, 0, Some(&kept));
                            }
                        }
                    }
                    self.duplication.ReleaseFrame().ok()?;
                    Some(pictured)
                }
                Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => Some(false),
                Err(_) => None,
            }
        }
    }

    /// The pixels of `area` (desktop coordinates) in the latest picture, as BGRA, top row first.
    pub fn read(&mut self, area: Area) -> Option<Vec<u8>> {
        let (left, top) = (area.x - self.bounds.left, area.y - self.bounds.top);
        let (width, height) = (area.width, area.height);
        if left < 0 || top < 0 || left + width as i32 > self.bounds.right - self.bounds.left || top + height as i32 > self.bounds.bottom - self.bounds.top || width == 0 || height == 0 {
            return None;
        }
        unsafe {
            let latest = self.latest.as_ref()?;
            if !self.reading.iter().any(|(w, h, _)| (*w, *h) == (width, height)) {
                if self.reading.len() >= 8 {
                    self.reading.clear();
                }
                let description = D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut texture = None;
                self.device.CreateTexture2D(&description, None, Some(&mut texture)).ok()?;
                self.reading.push((width, height, texture?));
            }
            let (_, _, reading) = self.reading.iter().find(|(w, h, _)| (*w, *h) == (width, height))?;
            let part = D3D11_BOX { left: left as u32, top: top as u32, front: 0, right: left as u32 + width, bottom: top as u32 + height, back: 1 };
            self.context.CopySubresourceRegion(reading, 0, 0, 0, 0, latest, 0, Some(&part));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // Asked without waiting, then slept on: waiting inside the call keeps a processor
            // busy for as long as the graphics card has not finished.
            self.context.Flush();
            let mut tries = 0;
            loop {
                match self.context.Map(reading, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut mapped)) {
                    Ok(()) => break,
                    Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING && tries < 40 => {
                        tries += 1;
                        std::thread::sleep(Duration::from_micros(500));
                    }
                    Err(_) => return None,
                }
            }
            let row = width as usize * 4;
            let mut pixels = vec![0u8; row * height as usize];
            for line in 0..height as usize {
                let source = std::slice::from_raw_parts((mapped.pData as *const u8).add(line * mapped.RowPitch as usize), row);
                pixels[line * row..(line + 1) * row].copy_from_slice(source);
            }
            self.context.Unmap(reading, 0);
            Some(pixels)
        }
    }
}
