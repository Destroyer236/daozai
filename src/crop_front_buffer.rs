use eframe::glow::{self, HasContext};
use eframe::egui_wgpu::capture::ReadbackRegion;
use windows::Win32::Foundation::RECT;

fn rgba_layout(w: i32, h: i32) -> Option<(usize, usize)> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let stride = (w as usize).checked_mul(4)?;
    Some((stride, stride.checked_mul(h as usize)?))
}

/// 客户区和窗口剪区的交集。交接时只读取这块像素，显示层按原来的屏幕位置放置。
pub(crate) fn visible_region(surface: [u32; 2], clip: RECT) -> Option<ReadbackRegion> {
    let [w, h] = surface.map(|v| v as i32);
    let (x, y) = (clip.left.max(0), clip.top.max(0));
    let (right, bottom) = (clip.right.min(w), clip.bottom.min(h));
    (right > x && bottom > y).then(|| ReadbackRegion {
        surface,
        origin: [x as u32, y as u32],
        size: [(right - x) as u32, (bottom - y) as u32],
    })
}

/// 调用方保证当前窗口的默认双缓冲已绑定，外框尚未调整。
pub(crate) fn read_region(gl: &glow::Context, region: ReadbackRegion, buffer: u32) -> Option<Vec<u8>> {
    let [hw, hh] = region.surface.map(|v| v as i32);
    let [x, y] = region.origin.map(|v| v as i32);
    let [w, h] = region.size.map(|v| v as i32);
    let (stride, len) = rgba_layout(w, h)?;
    let version = gl.version();
    if version.is_embedded || version.major < 3 {
        return None;
    }

    let mut raw = Vec::new();
    unsafe {
        // GL 的错误标记只能读取并清除。遇到已有错误就直接回退，保留其余标记。
        if gl.get_error() != glow::NO_ERROR {
            return None;
        }
        let pack = gl.get_parameter_i32(glow::PACK_ALIGNMENT);
        let source = gl.get_parameter_i32(glow::READ_BUFFER) as u32;
        let compatible = gl.get_parameter_i32(glow::READ_FRAMEBUFFER_BINDING) == 0
            && gl.get_parameter_i32(glow::DOUBLEBUFFER) != 0
            && gl.get_parameter_i32(glow::PIXEL_PACK_BUFFER_BINDING) == 0
            && gl.get_parameter_i32(glow::PACK_ROW_LENGTH) == 0
            && gl.get_parameter_i32(glow::PACK_SKIP_ROWS) == 0
            && gl.get_parameter_i32(glow::PACK_SKIP_PIXELS) == 0
            && matches!(pack, 1 | 2 | 4 | 8)
            && stride % pack as usize == 0;
        let mut viewport = [0; 4];
        gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
        if gl.get_error() != glow::NO_ERROR || !compatible || viewport != [0, 0, hw, hh] {
            return None;
        }

        raw.try_reserve_exact(len).ok()?;
        raw.resize(len, 0);
        gl.read_buffer(buffer);
        if gl.get_error() != glow::NO_ERROR {
            return None;
        }
        // GL 从左下角开始读取，窗口位置从左上角算起。
        gl.read_pixels(
            x,
            hh - y - h,
            w,
            h,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut raw)),
        );
        let read_ok = gl.get_error() == glow::NO_ERROR;
        gl.read_buffer(source);
        if gl.get_error() != glow::NO_ERROR || !read_ok {
            return None;
        }
    }

    flip_rows(&mut raw, stride);
    Some(raw)
}

pub(crate) fn usable_transparency(raw: &[u8]) -> bool {
    let mut visible = false;
    let mut transparent = false;
    for pixel in raw.chunks_exact(4) {
        let alpha = pixel[3];
        if pixel[..3].iter().any(|&channel| channel > alpha) {
            return false;
        }
        visible |= alpha > 0;
        transparent |= alpha < u8::MAX;
    }
    visible && transparent
}

fn flip_rows(raw: &mut [u8], stride: usize) {
    let half = raw.len() / stride / 2;
    let (top, bottom) = raw.split_at_mut(half * stride);
    for (first, last) in top.chunks_exact_mut(stride).zip(bottom.rchunks_exact_mut(stride)) {
        first.swap_with_slice(last);
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flip_rows_leaves_an_odd_middle_row_in_place() {
        let mut raw = [1, 2, 3, 4, 5, 6];
        flip_rows(&mut raw, 2);
        assert_eq!(raw, [5, 6, 3, 4, 1, 2]);
    }

    #[test]
    fn requires_visible_and_transparent_premultiplied_data() {
        assert!(usable_transparency(&[4, 8, 3, 16, 0, 0, 0, 0]));
        assert!(!usable_transparency(&[10, 0, 0, 2]));
        assert!(!usable_transparency(&[0, 0, 0, 0]));
        assert!(!usable_transparency(&[0, 0, 0, 255]));
    }

    #[test]
    fn reads_only_visible_pixels_in_client_coordinates() {
        let clip = RECT { left: -2, top: 1, right: 3, bottom: 10 };
        let region = visible_region([4, 3], clip).unwrap();
        assert_eq!(region.origin, [0, 1]);
        assert_eq!(region.size, [3, 2]);
        let top = RECT { left: 500, top: 0, right: 700, bottom: 42 };
        let region = visible_region([1200, 503], top).unwrap();
        assert_eq!((region.origin, region.size), ([500, 0], [200, 42]));
    }

    #[test]
    fn an_outside_or_empty_region_skips_the_read() {
        let clip = RECT { left: 5, top: 0, right: 6, bottom: 3 };
        assert_eq!(visible_region([4, 3], clip), None);
        assert_eq!(visible_region([4, 3], RECT::default()), None);
    }
}
