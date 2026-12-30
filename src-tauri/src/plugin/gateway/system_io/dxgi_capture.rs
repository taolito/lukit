#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
#[cfg(target_os = "windows")]
use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "windows")]
use crate::error::{LukitError, LukitResult};

#[inline]
fn bgra_to_rgba_in_place_scalar(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        let v = u32::from_ne_bytes([px[0], px[1], px[2], px[3]]);
        // Little-endian BGRA: [B, G, R, A] -> RGBA: [R, G, B, 255]
        let swapped =
            (v & 0x0000_FF00) | ((v & 0x00FF_0000) >> 16) | ((v & 0x0000_00FF) << 16) | 0xFF00_0000;
        px.copy_from_slice(&swapped.to_ne_bytes());
    }
}

#[inline]
fn copy_bgra_row_to_rgba_scalar(src_bgra: &[u8], dst_rgba: &mut [u8]) {
    for (s, d) in src_bgra.chunks_exact(4).zip(dst_rgba.chunks_exact_mut(4)) {
        let v = u32::from_ne_bytes([s[0], s[1], s[2], s[3]]);
        let swapped =
            (v & 0x0000_FF00) | ((v & 0x00FF_0000) >> 16) | ((v & 0x0000_00FF) << 16) | 0xFF00_0000;
        d.copy_from_slice(&swapped.to_ne_bytes());
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn bgra_to_rgba_in_place_avx2(buf: &mut [u8]) {
    use std::arch::x86_64::*;
    let mask = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, // lane 0
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, // lane 1
    );
    let alpha = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    let mut chunks = buf.chunks_exact_mut(32);
    for chunk in &mut chunks {
        let ptr = chunk.as_mut_ptr() as *mut __m256i;
        let v = _mm256_loadu_si256(ptr);
        let swapped = _mm256_or_si256(_mm256_shuffle_epi8(v, mask), alpha);
        _mm256_storeu_si256(ptr, swapped);
    }
    bgra_to_rgba_in_place_scalar(chunks.into_remainder());
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn bgra_to_rgba_in_place_ssse3(buf: &mut [u8]) {
    use std::arch::x86_64::*;
    let mask = _mm_setr_epi8(2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15);
    let alpha = _mm_set1_epi32(0xFF00_0000u32 as i32);
    let mut chunks = buf.chunks_exact_mut(16);
    for chunk in &mut chunks {
        let ptr = chunk.as_mut_ptr() as *mut __m128i;
        let v = _mm_loadu_si128(ptr);
        let swapped = _mm_or_si128(_mm_shuffle_epi8(v, mask), alpha);
        _mm_storeu_si128(ptr, swapped);
    }
    bgra_to_rgba_in_place_scalar(chunks.into_remainder());
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn copy_bgra_row_to_rgba_avx2(src_bgra: &[u8], dst_rgba: &mut [u8]) {
    use std::arch::x86_64::*;
    let len = src_bgra.len().min(dst_rgba.len());
    let vec_len = len & !31usize;
    let mask = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, // lane 0
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, // lane 1
    );
    let alpha = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    let mut i = 0usize;
    while i < vec_len {
        let s_ptr = src_bgra.as_ptr().add(i) as *const __m256i;
        let d_ptr = dst_rgba.as_mut_ptr().add(i) as *mut __m256i;
        let v = _mm256_loadu_si256(s_ptr);
        let swapped = _mm256_or_si256(_mm256_shuffle_epi8(v, mask), alpha);
        _mm256_storeu_si256(d_ptr, swapped);
        i += 32;
    }
    if vec_len < len {
        copy_bgra_row_to_rgba_scalar(&src_bgra[vec_len..len], &mut dst_rgba[vec_len..len]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn copy_bgra_row_to_rgba_ssse3(src_bgra: &[u8], dst_rgba: &mut [u8]) {
    use std::arch::x86_64::*;
    let len = src_bgra.len().min(dst_rgba.len());
    let vec_len = len & !15usize;
    let mask = _mm_setr_epi8(2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15);
    let alpha = _mm_set1_epi32(0xFF00_0000u32 as i32);
    let mut i = 0usize;
    while i < vec_len {
        let s_ptr = src_bgra.as_ptr().add(i) as *const __m128i;
        let d_ptr = dst_rgba.as_mut_ptr().add(i) as *mut __m128i;
        let v = _mm_loadu_si128(s_ptr);
        let swapped = _mm_or_si128(_mm_shuffle_epi8(v, mask), alpha);
        _mm_storeu_si128(d_ptr, swapped);
        i += 16;
    }
    if vec_len < len {
        copy_bgra_row_to_rgba_scalar(&src_bgra[vec_len..len], &mut dst_rgba[vec_len..len]);
    }
}

/// 高速原地 BGRA -> RGBA 转换：x86_64 下自动启用 AVX2 / SSSE3 SIMD（4K 帧 ~1-2ms），其他架构回退标量实现
#[inline]
pub(super) fn bgra_to_rgba_in_place(buf: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::is_x86_feature_detected!("avx2") {
            unsafe {
                bgra_to_rgba_in_place_avx2(buf);
            }
            return;
        }
        if std::is_x86_feature_detected!("ssse3") {
            unsafe {
                bgra_to_rgba_in_place_ssse3(buf);
            }
            return;
        }
    }
    bgra_to_rgba_in_place_scalar(buf);
}

/// 高速行拷贝 BGRA -> RGBA：x86_64 下自动启用 AVX2 / SSSE3 SIMD
#[inline]
pub(super) fn copy_bgra_row_to_rgba(src_bgra: &[u8], dst_rgba: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::is_x86_feature_detected!("avx2") {
            unsafe {
                copy_bgra_row_to_rgba_avx2(src_bgra, dst_rgba);
            }
            return;
        }
        if std::is_x86_feature_detected!("ssse3") {
            unsafe {
                copy_bgra_row_to_rgba_ssse3(src_bgra, dst_rgba);
            }
            return;
        }
    }
    copy_bgra_row_to_rgba_scalar(src_bgra, dst_rgba);
}

/// 采样检测 BGRA 缓冲区是否为异常全黑帧（16×16 网格最多 256 个采样点，正常画面首像素即短路返回）：
/// 在 Windows 10/11 部分驱动、混合显卡（Optimus）、MPO 或 DuplicateOutput 首帧下，
/// 即使 LastPresentTime != 0 且 AccumulatedFrames > 0，表面像素仍可能全为 0。
/// 若整屏采样全为纯黑 (R=G=B=0)，绝不污染缓存，立即回退至 GDI BitBlt 抓取真实桌面。
pub(super) fn is_sampled_bgra_all_black_slice(
    buf: &[u8],
    row_pitch: usize,
    width: u32,
    height: u32,
) -> bool {
    if width == 0 || height == 0 {
        return true;
    }
    const GRID: u32 = 16;
    let step_x = (width / GRID).max(1);
    let step_y = (height / GRID).max(1);
    let mut y = step_y / 2;
    while y < height {
        let row_off = (y as usize).saturating_mul(row_pitch);
        let mut x = step_x / 2;
        while x < width {
            let off = row_off.saturating_add((x as usize) * 4);
            if off + 2 < buf.len() && (buf[off] | buf[off + 1] | buf[off + 2]) != 0 {
                return false;
            }
            x = x.saturating_add(step_x);
        }
        y = y.saturating_add(step_y);
    }
    true
}

#[cfg(target_os = "windows")]
mod imp {
    use super::{
        copy_bgra_row_to_rgba, is_sampled_bgra_all_black_slice, AtomicU32, AtomicU64, LukitError,
        LukitResult, Mutex, OnceLock, Ordering,
    };
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
        DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO,
    };

    /// 连续捕获到全黑帧达到该次数后，熔断 DXGI 10 分钟并直接走 GDI，避免每次截屏白等重试超时
    const DXGI_BLACK_CIRCUIT_THRESHOLD: u32 = 2;
    const DXGI_BLACK_COOLDOWN_SECS: u64 = 600;

    static DXGI_BLACK_STREAK: AtomicU32 = AtomicU32::new(0);
    static DXGI_BYPASS_UNTIL_SECS: AtomicU64 = AtomicU64::new(0);

    fn now_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    struct OutputDup {
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        duplication: IDXGIOutputDuplication,
        staging: Option<ID3D11Texture2D>,
        cached_rgba: Vec<u8>,
        has_frame: bool,
    }

    // D3D11/DXGI COM 接口在 Mutex 独占保护下跨工作线程安全访问
    unsafe impl Send for OutputDup {}

    struct DxgiCaptureState {
        outputs: Vec<OutputDup>,
    }

    static DXGI_STATE: OnceLock<Mutex<Option<DxgiCaptureState>>> = OnceLock::new();

    fn state_mutex() -> &'static Mutex<Option<DxgiCaptureState>> {
        DXGI_STATE.get_or_init(|| Mutex::new(None))
    }

    fn init_dxgi_state() -> LukitResult<DxgiCaptureState> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()
                .map_err(|e| LukitError::InvalidPluginAction(format!("DXGI 工厂初始化失败：{e}")))?;

            let mut outputs = Vec::new();
            let mut adapter_idx = 0u32;
            loop {
                let adapter: IDXGIAdapter1 = match factory.EnumAdapters1(adapter_idx) {
                    Ok(a) => a,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(_) => break,
                };
                adapter_idx += 1;

                let mut adapter_outputs = Vec::new();
                let mut out_idx = 0u32;
                loop {
                    let output = match adapter.EnumOutputs(out_idx) {
                        Ok(o) => o,
                        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                        Err(_) => break,
                    };
                    out_idx += 1;

                    let desc = match output.GetDesc() {
                        Ok(d) => d,
                        Err(_) => continue,
                    };
                    if !desc.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    // 若存在旋转屏，退回 GDI 以保证几何方向完全一致
                    if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                        && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
                    {
                        return Err(LukitError::InvalidPluginAction(
                            "检测到旋转显示器，回退至 GDI 抓屏".into(),
                        ));
                    }
                    let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left).max(0)
                        as u32;
                    let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top).max(0)
                        as u32;
                    if w == 0 || h == 0 {
                        continue;
                    }
                    adapter_outputs.push((
                        output,
                        desc.DesktopCoordinates.left,
                        desc.DesktopCoordinates.top,
                        w,
                        h,
                    ));
                }

                if adapter_outputs.is_empty() {
                    continue;
                }

                let mut device: Option<ID3D11Device> = None;
                let mut context: Option<ID3D11DeviceContext> = None;
                let feature_levels = [D3D_FEATURE_LEVEL_11_0];
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    windows::Win32::Foundation::HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .map_err(|e| {
                    LukitError::InvalidPluginAction(format!("D3D11 设备创建失败：{e}"))
                })?;

                let device = device
                    .ok_or_else(|| LukitError::InvalidPluginAction("D3D11 设备为空".into()))?;
                let context = context
                    .ok_or_else(|| LukitError::InvalidPluginAction("D3D11 上下文为空".into()))?;

                for (output, left, top, width, height) in adapter_outputs {
                    let output1: IDXGIOutput1 = output.cast().map_err(|e| {
                        LukitError::InvalidPluginAction(format!("获取 IDXGIOutput1 失败：{e}"))
                    })?;
                    let duplication = output1.DuplicateOutput(&device).map_err(|e| {
                        LukitError::InvalidPluginAction(format!("DuplicateOutput 失败：{e}"))
                    })?;
                    outputs.push(OutputDup {
                        left,
                        top,
                        width,
                        height,
                        device: device.clone(),
                        context: context.clone(),
                        duplication,
                        staging: None,
                        cached_rgba: vec![0u8; (width as usize) * (height as usize) * 4],
                        has_frame: false,
                    });
                }
            }

            if outputs.is_empty() {
                return Err(LukitError::InvalidPluginAction(
                    "未发现可用的 DXGI 桌面输出".into(),
                ));
            }
            Ok(DxgiCaptureState { outputs })
        }
    }

    enum AcquireStatus {
        Updated,
        Unchanged,
        AccessLost,
        BlackFrame,
        Unsupported(String),
    }

    /// 冷启动且桌面静止时，用高速 GDI BitBlt + SIMD 立即填充首帧缓存，
    /// 避免 DXGI AcquireNextFrame 白等 130ms 超时，同时让后续截屏直接命中热缓存（~3-8ms）。
    fn seed_cold_output_via_gdi(out: &mut OutputDup) -> bool {
        if let Ok(gdi_rgba) =
            super::super::capture::capture_windows_gdi_rgba(out.left, out.top, out.width, out.height)
        {
            if gdi_rgba.len() == out.cached_rgba.len() {
                out.cached_rgba = gdi_rgba;
                out.has_frame = true;
                return true;
            }
        }
        false
    }

    fn refresh_output_frame(out: &mut OutputDup, force_fresh: bool) -> AcquireStatus {
        unsafe {
            // Windows DXGI Desktop Duplication 刚建立会话的首帧以及仅光标移动时，
            // AcquireNextFrame 常返回 Ok(()) 但 LastPresentTime == 0 或 AccumulatedFrames == 0，
            // 甚至在部分驱动/混合显卡上表面像素全为 0（纯黑帧）。
            // 冷启动时仅做极短探测（最多 2 次 × 8ms），若桌面静止立即用 GDI 填充首帧缓存；
            // 热态下非阻塞排空连续的光标/元数据帧（最多 6 次 timeout=0），避免长截图滚轮后读到过期缓存帧。
            let max_attempts = if !out.has_frame {
                2
            } else if force_fresh {
                3
            } else {
                6
            };

            let mut saw_black_frame = false;

            for attempt in 0..max_attempts {
                let timeout_ms = if !out.has_frame {
                    8
                } else if force_fresh {
                    if attempt == 0 {
                        16
                    } else {
                        8
                    }
                } else {
                    0
                };

                let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource = None;
                match out
                    .duplication
                    .AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource)
                {
                    Ok(()) => {}
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                        return if out.has_frame && !saw_black_frame {
                            AcquireStatus::Unchanged
                        } else if saw_black_frame {
                            AcquireStatus::BlackFrame
                        } else if seed_cold_output_via_gdi(out) {
                            AcquireStatus::Updated
                        } else {
                            AcquireStatus::Unsupported("DXGI 首帧等待超时，回退 GDI".into())
                        };
                    }
                    Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                        return AcquireStatus::AccessLost;
                    }
                    Err(e) => {
                        return AcquireStatus::Unsupported(format!("AcquireNextFrame 失败：{e}"));
                    }
                }

                // LastPresentTime == 0 或 AccumulatedFrames == 0 表示本次通知未呈递桌面像素
                if frame_info.LastPresentTime == 0 || frame_info.AccumulatedFrames == 0 {
                    let _ = out.duplication.ReleaseFrame();
                    continue;
                }

                let copy_result = (|| -> Result<(), AcquireStatus> {
                    let res = resource
                        .ok_or_else(|| AcquireStatus::Unsupported("DXGI 帧资源为空".into()))?;
                    let src_tex: ID3D11Texture2D = res.cast().map_err(|e| {
                        AcquireStatus::Unsupported(format!("帧资源转换 Texture2D 失败：{e}"))
                    })?;
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    src_tex.GetDesc(&mut desc);
                    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                        return Err(AcquireStatus::Unsupported(format!(
                            "非标准 8-bit BGRA 桌面格式（{:?}），回退 GDI",
                            desc.Format
                        )));
                    }
                    if desc.Width != out.width || desc.Height != out.height {
                        return Err(AcquireStatus::AccessLost);
                    }

                    if out.staging.is_none() {
                        let mut staging_desc = desc;
                        staging_desc.Usage = D3D11_USAGE_STAGING;
                        staging_desc.BindFlags = 0;
                        staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                        staging_desc.MiscFlags = 0;
                        let mut created = None;
                        out.device
                            .CreateTexture2D(&staging_desc, None, Some(&mut created))
                            .map_err(|e| {
                                AcquireStatus::Unsupported(format!(
                                    "创建 Staging Texture 失败：{e}"
                                ))
                            })?;
                        out.staging = created;
                    }

                    let staging = out
                        .staging
                        .as_ref()
                        .ok_or_else(|| AcquireStatus::Unsupported("Staging Texture 缺失".into()))?;
                    out.context.CopyResource(staging, &src_tex);

                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    out.context
                        .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                        .map_err(|e| {
                            AcquireStatus::Unsupported(format!("Map Staging Texture 失败：{e}"))
                        })?;

                    let row_bytes = (out.width as usize) * 4;
                    let row_pitch = mapped.RowPitch as usize;
                    let total_mapped = row_pitch
                        .saturating_mul((out.height as usize).saturating_sub(1))
                        .saturating_add(row_bytes);
                    let mapped_slice =
                        std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped);

                    if is_sampled_bgra_all_black_slice(
                        mapped_slice,
                        row_pitch,
                        out.width,
                        out.height,
                    ) {
                        out.context.Unmap(staging, 0);
                        return Err(AcquireStatus::BlackFrame);
                    }

                    if row_pitch == row_bytes {
                        // 连续显存布局：整块单次 SIMD 转换
                        copy_bgra_row_to_rgba(mapped_slice, &mut out.cached_rgba);
                    } else {
                        for y in 0..(out.height as usize) {
                            let s_off = y * row_pitch;
                            let src_row = &mapped_slice[s_off..s_off + row_bytes];
                            let dst_row =
                                &mut out.cached_rgba[y * row_bytes..(y + 1) * row_bytes];
                            copy_bgra_row_to_rgba(src_row, dst_row);
                        }
                    }
                    out.context.Unmap(staging, 0);
                    out.has_frame = true;
                    Ok(())
                })();

                let _ = out.duplication.ReleaseFrame();

                match copy_result {
                    Ok(()) => return AcquireStatus::Updated,
                    Err(AcquireStatus::BlackFrame) => {
                        saw_black_frame = true;
                        continue;
                    }
                    Err(status) => return status,
                }
            }

            if saw_black_frame {
                AcquireStatus::BlackFrame
            } else if out.has_frame {
                AcquireStatus::Unchanged
            } else if seed_cold_output_via_gdi(out) {
                AcquireStatus::Updated
            } else {
                AcquireStatus::Unsupported("DXGI 首帧未呈递桌面像素，回退 GDI".into())
            }
        }
    }

    pub fn release_dxgi_state() {
        if let Some(m) = DXGI_STATE.get() {
            if let Ok(mut guard) = m.lock() {
                *guard = None;
            }
        }
    }

    pub fn capture_region_dxgi(
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        force_fresh: bool,
    ) -> LukitResult<Vec<u8>> {
        let bypass_until = DXGI_BYPASS_UNTIL_SECS.load(Ordering::Acquire);
        if bypass_until != 0 && now_secs() < bypass_until {
            return Err(LukitError::InvalidPluginAction(
                "DXGI 处于全黑帧熔断冷却期，直接使用 GDI".into(),
            ));
        }

        let mut guard = state_mutex()
            .lock()
            .map_err(|_| LukitError::InvalidPluginAction("DXGI 状态锁异常".into()))?;
        if guard.is_none() {
            *guard = Some(init_dxgi_state()?);
        }

        let req_right = x.saturating_add(width as i32);
        let req_bottom = y.saturating_add(height as i32);

        let mut any_hit = false;
        let mut need_reset = false;
        let mut hit_black_frame = false;
        let mut fallback_reason: Option<String> = None;

        if let Some(state) = guard.as_mut() {
            for out in &mut state.outputs {
                let out_right = out.left.saturating_add(out.width as i32);
                let out_bottom = out.top.saturating_add(out.height as i32);
                let inter_left = x.max(out.left);
                let inter_top = y.max(out.top);
                let inter_right = req_right.min(out_right);
                let inter_bottom = req_bottom.min(out_bottom);
                if inter_left >= inter_right || inter_top >= inter_bottom {
                    continue;
                }
                any_hit = true;
                match refresh_output_frame(out, force_fresh) {
                    AcquireStatus::Updated | AcquireStatus::Unchanged => {}
                    AcquireStatus::AccessLost => {
                        need_reset = true;
                        fallback_reason = Some("DXGI 会话失效，回退 GDI".into());
                        break;
                    }
                    AcquireStatus::BlackFrame => {
                        need_reset = true;
                        hit_black_frame = true;
                        fallback_reason = Some("DXGI 捕获到全黑帧，自动回退 GDI".into());
                        break;
                    }
                    AcquireStatus::Unsupported(msg) => {
                        fallback_reason = Some(msg);
                        break;
                    }
                }
            }
        }

        if need_reset {
            *guard = None;
        }
        if hit_black_frame {
            let streak = DXGI_BLACK_STREAK.fetch_add(1, Ordering::AcqRel) + 1;
            if streak >= DXGI_BLACK_CIRCUIT_THRESHOLD {
                DXGI_BYPASS_UNTIL_SECS.store(
                    now_secs().saturating_add(DXGI_BLACK_COOLDOWN_SECS),
                    Ordering::Release,
                );
            }
        }
        if let Some(reason) = fallback_reason {
            return Err(LukitError::InvalidPluginAction(reason));
        }
        if !any_hit {
            return Err(LukitError::InvalidPluginAction(
                "目标区域未命中任何 DXGI 显示器输出".into(),
            ));
        }

        DXGI_BLACK_STREAK.store(0, Ordering::Release);

        let state = guard.as_ref().unwrap();
        // 单屏完整匹配快路径：单次连续 memcpy，跳过逐行循环与额外清零
        if let Some(exact) = state
            .outputs
            .iter()
            .find(|o| o.left == x && o.top == y && o.width == width && o.height == height)
        {
            return Ok(exact.cached_rgba.clone());
        }

        let dst_stride = (width as usize) * 4;
        let mut rgba = vec![0u8; dst_stride * (height as usize)];

        for out in &state.outputs {
            let out_right = out.left.saturating_add(out.width as i32);
            let out_bottom = out.top.saturating_add(out.height as i32);
            let inter_left = x.max(out.left);
            let inter_top = y.max(out.top);
            let inter_right = req_right.min(out_right);
            let inter_bottom = req_bottom.min(out_bottom);
            if inter_left >= inter_right || inter_top >= inter_bottom {
                continue;
            }
            let copy_w = (inter_right - inter_left) as usize;
            let copy_h = (inter_bottom - inter_top) as usize;
            let src_x = (inter_left - out.left) as usize;
            let src_y = (inter_top - out.top) as usize;
            let dst_x = (inter_left - x) as usize;
            let dst_y = (inter_top - y) as usize;
            let src_stride = (out.width as usize) * 4;
            let copy_bytes = copy_w * 4;

            for row in 0..copy_h {
                let s_off = (src_y + row) * src_stride + src_x * 4;
                let d_off = (dst_y + row) * dst_stride + dst_x * 4;
                rgba[d_off..d_off + copy_bytes]
                    .copy_from_slice(&out.cached_rgba[s_off..s_off + copy_bytes]);
            }
        }

        Ok(rgba)
    }
}

#[cfg(target_os = "windows")]
pub(super) fn capture_region_dxgi(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    force_fresh: bool,
) -> LukitResult<Vec<u8>> {
    imp::capture_region_dxgi(x, y, width, height, force_fresh)
}

/// 释放常驻的 DXGI 桌面复制设备、Staging 纹理与全屏帧缓存，保证空闲及退出时零 GPU/内存驻留
pub fn release_dxgi_state() {
    #[cfg(target_os = "windows")]
    imp::release_dxgi_state();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampled_black_detection_distinguishes_blank_and_real_frames() {
        let w = 64u32;
        let h = 64u32;
        let pitch = (w as usize) * 4;
        // 仅 Alpha=255 但 RGB 全 0 仍视为全黑空帧
        let mut buf = vec![0u8; pitch * (h as usize)];
        for px in buf.chunks_exact_mut(4) {
            px[3] = 255;
        }
        assert!(is_sampled_bgra_all_black_slice(&buf, pitch, w, h));

        // 任一采样点有非零 RGB 像素即视为有效桌面画面
        let mid_off = (34 * pitch) + (34 * 4);
        buf[mid_off + 1] = 42;
        assert!(!is_sampled_bgra_all_black_slice(&buf, pitch, w, h));
    }

    #[test]
    fn simd_bgra_to_rgba_matches_scalar_across_lengths() {
        for pixel_count in [0usize, 1, 3, 4, 7, 8, 9, 15, 16, 17, 33, 128] {
            let mut src = Vec::with_capacity(pixel_count * 4);
            for i in 0..pixel_count {
                src.push((i.wrapping_mul(37) & 0xFF) as u8); // B
                src.push((i.wrapping_mul(73) & 0xFF) as u8); // G
                src.push((i.wrapping_mul(131) & 0xFF) as u8); // R
                src.push((i.wrapping_mul(17) & 0xFF) as u8); // A (should become 255)
            }
            let mut expected = src.clone();
            bgra_to_rgba_in_place_scalar(&mut expected);

            let mut in_place = src.clone();
            bgra_to_rgba_in_place(&mut in_place);
            assert_eq!(in_place, expected, "in-place mismatch at {pixel_count} pixels");

            let mut copied = vec![0u8; src.len()];
            copy_bgra_row_to_rgba(&src, &mut copied);
            assert_eq!(copied, expected, "copy mismatch at {pixel_count} pixels");
        }
    }
}
