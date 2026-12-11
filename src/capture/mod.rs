//! Screen capture backend (DXGI Desktop Duplication + GDI fallback).

pub mod dxgi;
pub mod gdi;

use crate::types::CapturedImage;

/// Captures the entire virtual desktop, trying DXGI Desktop Duplication first
/// and automatically falling back to GDI `BitBlt` on any error.
pub fn capture_virtual_screen() -> Result<CapturedImage, String> {
    match dxgi::capture_dxgi() {
        Ok(image) => Ok(image),
        Err(dxgi_err) => gdi::capture_gdi()
            .map_err(|gdi_err| format!("DXGI capture failed ({dxgi_err}); GDI fallback failed ({gdi_err})")),
    }
}
