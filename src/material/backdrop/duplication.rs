//! 用 DXGI Desktop Duplication 提供材质底片。像素留在本机，只读回岛体区域。
use windows::core::{Error, Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_TYPE, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1, IDXGIOutput6,
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_FOUND,
    DXGI_ERROR_UNSUPPORTED, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

use super::{read_texture, Monitor, ScreenRect};

fn can_reuse(area: &D3D11_BOX, dirty: &[RECT], metadata_size: u32) -> bool {
    // 总字节数还包含移动区域。仅当脏矩形覆盖全部元数据时才跳过复制。
    !dirty.is_empty() && std::mem::size_of_val(dirty) == metadata_size as usize
        && dirty.iter().all(|r| r.right <= area.left as i32 || r.left >= area.right as i32
            || r.bottom <= area.top as i32 || r.top >= area.bottom as i32)
}

pub(super) struct Duplication {
    pub(super) monitor: Monitor,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    session: IDXGIOutputDuplication,
    latest: Option<(ScreenRect, ID3D11Texture2D)>,
    staging: Option<((i32, i32), ID3D11Texture2D)>,
}

impl Duplication {
    pub(super) fn new(monitor: Monitor) -> Result<Self> {
        let (adapter, output) = output_for(monitor)?;
        let desc = unsafe { output.GetDesc()? };
        let color_space = output
            .cast::<IDXGIOutput6>()
            .ok()
            .map(|output| unsafe { output.GetDesc1() }.map(|desc| desc.ColorSpace))
            .transpose()?;
        if !supports_mode(desc.Rotation, color_space) {
            return Err(Error::from(DXGI_ERROR_UNSUPPORTED));
        }

        let mut device = None;
        let mut context = None;
        // DuplicateOutput 要求 D3D11 设备与目标显示器使用同一适配器。
        unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.ok_or(E_FAIL)?;
        let context = context.ok_or(E_FAIL)?;
        let session = unsafe { output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)? };
        Ok(Self {
            monitor,
            device,
            context,
            session,
            latest: None,
            staging: None,
        })
    }

    pub(super) fn read(
        &mut self,
        rect: ScreenRect,
        canvas: ScreenRect,
        recrop: bool,
    ) -> Result<Option<Vec<u8>>> {
        let area = canvas.source_box(self.monitor.bounds).ok_or(DXGI_ERROR_ACCESS_LOST)?;
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        let fresh = match unsafe { self.session.AcquireNextFrame(0, &mut info, &mut resource) } {
            Ok(()) => {
                let fresh = self.latest.as_ref().is_none_or(|(cached, _)| *cached != canvas)
                    || info.LastPresentTime != 0 && !self.unchanged(&area, info.TotalMetadataBufferSize);
                let copied = if fresh {
                    self.cache_frame(resource, canvas, &area)
                } else {
                    Ok(())
                };
                // 每一次成功获取都需要释放帧，包括鼠标事件和复制失败。
                let released = unsafe { self.session.ReleaseFrame() };
                copied?;
                released?;
                fresh
            }
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => false,
            Err(error) => return Err(error),
        };
        let Some((cached, texture)) = self.latest.as_ref().filter(|_| fresh || recrop) else {
            return Ok(None);
        };
        // 窗口移动后尚未收到新帧时，只能重裁旧缓存确实覆盖的部分。
        let Some(src_box) = rect.source_box(*cached) else { return Ok(None) };
        read_texture(
            &self.device,
            &self.context,
            &mut self.staging,
            texture,
            rect,
            &src_box,
        )
        .map(Some)
    }

    fn unchanged(&self, area: &D3D11_BOX, bytes: u32) -> bool {
        let mut dirty = [RECT::default(); 64];
        if bytes == 0 || bytes as usize > std::mem::size_of_val(&dirty) {
            return false;
        }
        let mut used = 0;
        if unsafe { self.session.GetFrameDirtyRects(bytes, dirty.as_mut_ptr(), &mut used) }.is_err() || used != bytes {
            return false;
        }
        can_reuse(area, &dirty[..used as usize / std::mem::size_of::<RECT>()], bytes)
    }

    fn cache_frame(&mut self, resource: Option<IDXGIResource>, canvas: ScreenRect, area: &D3D11_BOX) -> Result<()> {
        let texture = resource.ok_or(E_FAIL)?.cast::<ID3D11Texture2D>()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Width != self.monitor.bounds.width as u32
            || desc.Height != self.monitor.bounds.height as u32
        {
            return Err(Error::from(DXGI_ERROR_ACCESS_LOST));
        }
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(Error::from(DXGI_ERROR_UNSUPPORTED));
        }
        if self.latest.as_ref().is_none_or(|(r, _)| r.width != canvas.width || r.height != canvas.height) {
            // 透明交换链的客户区覆盖展开后的岛体，静止桌面也能重裁，无需保留整屏纹理。
            let cache = D3D11_TEXTURE2D_DESC {
                Width: canvas.width as u32,
                Height: canvas.height as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: 0,
                CPUAccessFlags: 0,
                MiscFlags: 0,
                ..desc
            };
            let mut latest = None;
            unsafe { self.device.CreateTexture2D(&cache, None, Some(&mut latest))? };
            self.latest = Some((canvas, latest.ok_or(E_FAIL)?));
        }
        let (cached, latest) = self.latest.as_mut().ok_or(E_FAIL)?;
        unsafe { self.context.CopySubresourceRegion(&*latest, 0, 0, 0, 0, &texture, 0, Some(area)) };
        *cached = canvas;
        Ok(())
    }
}

fn output_for(monitor: Monitor) -> Result<(IDXGIAdapter1, IDXGIOutput)> {
    let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>()? };
    for index in 0.. {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(error) => return Err(error),
        };
        for index in 0.. {
            let output = match unsafe { adapter.EnumOutputs(index) } {
                Ok(output) => output,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(error),
            };
            let desc = unsafe { output.GetDesc()? };
            if desc.Monitor == monitor.handle && desc.AttachedToDesktop.as_bool() {
                return Ok((adapter, output));
            }
        }
    }
    Err(Error::from(DXGI_ERROR_NOT_FOUND))
}

fn supports_mode(rotation: DXGI_MODE_ROTATION, color_space: Option<DXGI_COLOR_SPACE_TYPE>) -> bool {
    // 保持原有的旋转显示器和 HDR 取样行为。
    rotation == DXGI_MODE_ROTATION_IDENTITY
        && color_space.is_none_or(|space| space == DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxgi_caches_only_the_visible_canvas_and_recrops_when_the_island_opens() {
        let monitor = ScreenRect { x: -3840, y: -200, width: 3840, height: 2160 };
        let canvas = ScreenRect { x: -2400, y: -200, width: 960, height: 720 };
        let area = canvas.clipped_to(monitor).unwrap();
        assert_eq!(area, canvas);
        assert_eq!(ScreenRect { y: -250, ..canvas }.clipped_to(monitor).unwrap().height, 670);
        assert!(ScreenRect { x: 0, ..canvas }.clipped_to(monitor).is_none());
        let collapsed = ScreenRect { x: -2120, y: -200, width: 400, height: 64 };
        assert_eq!(collapsed.source_box(area).unwrap().left, 280);
        assert_eq!(canvas.source_box(area).unwrap().bottom, 720);
        assert!(ScreenRect { x: -2401, ..canvas }.source_box(area).is_none());
        assert_eq!(area.source_box(monitor).unwrap().left, 1440);
    }

    #[test]
    fn dxgi_skips_only_complete_dirty_lists_outside_the_cached_window() {
        let area = D3D11_BOX { left: 40, top: 0, right: 90, bottom: 30, front: 0, back: 1 };
        let outside = RECT { left: 0, top: 0, right: 40, bottom: 70 };
        let inside = RECT { right: 41, ..outside };
        let bytes = std::mem::size_of::<RECT>() as u32;
        assert!(can_reuse(&area, &[outside], bytes));
        assert!(!can_reuse(&area, &[outside, inside], bytes * 2));
        // 缺少移动区域、元数据为空或大小异常时，保守地重新读取。
        assert!(!can_reuse(&area, &[outside], bytes + 24));
        assert!(!can_reuse(&area, &[], 0));
        assert!(!can_reuse(&area, &[outside], bytes - 1));
    }
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_MODE_ROTATION_ROTATE90,
    };

    #[test]
    fn dxgi_material_uses_wgc_for_rotation_and_hdr() {
        assert!(supports_mode(
            DXGI_MODE_ROTATION_IDENTITY,
            Some(DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709)
        ));
        assert!(supports_mode(DXGI_MODE_ROTATION_IDENTITY, None));
        assert!(!supports_mode(DXGI_MODE_ROTATION_ROTATE90, None));
        assert!(!supports_mode(
            DXGI_MODE_ROTATION_IDENTITY,
            Some(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
        ));
    }
}
