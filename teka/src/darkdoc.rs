//! A dark look for documents (0.50.1). Word, Excel and PDF are painted by Windows on white paper; Teka takes the live
//! picture of its own window (Windows.Graphics.Capture), turns the lightness over in a pixel shader and lays the result
//! over the document. The layer lets the mouse through, so scrolling, selecting and links stay with the document.
//! Hue is kept (links stay blue, red stays red), and coloured text is made light enough to read.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::{s, Interface, Result, PCWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UINT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The most places cut out of the layer (open menus).
const HOLES: usize = 8;

const SHADER: &str = r"
cbuffer P : register(b0) { float2 off; float2 n; float2 size; float2 pad; float4 back; float4 holes[8]; };
Texture2D<float4> t : register(t0);
Texture2D<uint> kind : register(t1); // `find_kinds`: 0 — paper and ink, 1 — as it is, 2 — a light fill
float4 vs(uint i : SV_VertexID) : SV_Position { float2 u = float2((i << 1) & 2, i & 2); return float4(u * float2(2, -2) + float2(-1, 1), 0, 1); }
float3 lin(float3 c) { return c <= .04045 ? c / 12.92 : pow(abs(c + .055) / 1.055, 2.4); }
float3 srgb(float3 c) { c = saturate(c); return c <= .0031308 ? c * 12.92 : 1.055 * pow(c, 1 / 2.4) - .055; }
float3 lab(float3 c) {
    c = lin(c);
    float3 l = pow(max(float3(dot(c, float3(.4122214708, .5363325363, .0514459929)), dot(c, float3(.2119034982, .6806995451, .1073969566)), dot(c, float3(.0883024619, .2817188376, .6299787005))), 0), 1 / 3.0);
    return float3(dot(l, float3(.2104542553, .7936177850, -.0040720468)), dot(l, float3(1.9779984951, -2.4285922050, .4505937099)), dot(l, float3(.0259040371, .7827717662, -.8086757660)));
}
float3 rgb(float3 o) {
    float3 l = float3(o.x + .3963377774 * o.y + .2158037573 * o.z, o.x - .1055613458 * o.y - .0638541728 * o.z, o.x - .0894841775 * o.y - 1.2914855480 * o.z);
    l = l * l * l;
    return srgb(float3(dot(l, float3(4.0767416621, -3.3077115913, .2309699292)), dot(l, float3(-1.2684380046, 2.6097574011, -.3413193965)), dot(l, float3(-.0041960863, -.7034186147, 1.7076147010))));
}
bool black(float2 q) { return all(t.Load(int3(q + off, 0)).rgb < .012); }
// PDF pages lie on black: black all the way to the left or the right edge is that table, not ink
bool table(float2 q) {
    if (!black(q)) return false;
    bool l = true, r = true;
    for (int i = 0; i < 12; i++) { l = l && black(float2(lerp(1, q.x, i / 12.0), q.y)); r = r && black(float2(lerp(size.x - 30, q.x, i / 12.0), q.y)); }
    return l || r || q.x > size.x - 32;
}
float4 ps(float4 p : SV_Position) : SV_Target {
    for (int i = 0; i < (int)n.x; i++) if (all(p.xy >= holes[i].xy) && all(p.xy < holes[i].zw)) return 0;
    if (n.y > 0 && table(p.xy)) return float4(back.rgb * .55, 1);
    float3 raw = t.Load(int3(p.xy + off, 0)).rgb;
    uint m = kind.Load(int3(p.xy, 0));
    if (m == 1) return float4(raw, 1);
    float3 o = lab(raw), b = lab(back.rgb);
    float c = length(o.yz), k = saturate(c / .12);
    float up = pow(saturate(1 - o.x), .8), l = b.x + (.92 - b.x) * up;
    // coloured text gets lighter than its lightness turned over, or it could not be read; pale fills of cells stay dark
    l += (max(l, .70) - l) * k * saturate((.93 - o.x) / .25);
    // bright ink — yellow, light blue — is not a fill: on dark paper it must be bright
    if (m == 0 && c > .03 && o.x > .7) {
        // the coloured edges of smoothed letters are not bright ink: there is something darker next to them
        float low = 1;
        for (int i = -2; i <= 2; i++) low = min(low, lab(t.Load(int3(clamp(p.xy + float2(i, 0), 0, size - 1) + off, 0)).rgb).x);
        if (low < o.x - .15) c = 0;
    }
    if (m == 0) l = max(l, lerp(l, .86, saturate((c - .02) / .1) * saturate((o.x - .7) / .1)));
    return float4(rgb(float3(l, o.yz * (1 - .12 * k) + b.yz * (1 - up))), 1);
}
";

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Default)]
struct Params {
    off: [f32; 2],
    n: [f32; 2],
    size: [f32; 4],
    back: [f32; 4],
    holes: [[f32; 4]; HOLES],
}

#[derive(Clone, Copy, PartialEq)]
pub enum Doc {
    Text,
    Sheet,
    Pdf,
}

impl Doc {
    pub fn of(p: &std::path::Path) -> Self {
        match p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
            Some("pdf") => Doc::Pdf,
            Some("xls" | "xlsx" | "xlsm" | "xlsb" | "ods" | "csv") => Doc::Sheet,
            _ => Doc::Text,
        }
    }
}

pub struct Dark {
    pub wnd: HWND,
    owner: HWND,
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    rt: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    taken: SizeInt32,
    /// The last picture of the window.
    src: Option<ID3D11ShaderResourceView>,
    chain: IDXGISwapChain1,
    size: (u32, u32),
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    last: Option<Params>,
    /// The picture for the processor, to tell photos and fills from paper: the texture, its size; what was found, as a
    /// texture for the shader.
    read: Option<(ID3D11Texture2D, u32, u32)>,
    kinds: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    _comp: (IDCompositionDevice, IDCompositionTarget, IDCompositionVisual),
    alive: Arc<AtomicBool>,
    /// Where it is on the screen: x, y, width, height.
    shown: Option<[i32; 4]>,
}

fn compile(name: windows::core::PCSTR, target: windows::core::PCSTR) -> Result<Vec<u8>> {
    let mut out = None;
    unsafe {
        D3DCompile(SHADER.as_ptr() as *const _, SHADER.len(), None, None, None, name, target, 0, 0, &mut out, None)?;
        let b = out.ok_or(windows::core::Error::empty())?;
        Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
    }
}

impl Dark {
    /// `owner` — the window with the document; `class` — a window class for the layer; `wake` is called from another
    /// thread when there is a new picture.
    pub fn new(owner: HWND, class: PCWSTR, wake: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
            let (dev, ctx) = (dev.ok_or(windows::core::Error::empty())?, ctx.ok_or(windows::core::Error::empty())?);
            let dxgi: IDXGIDevice = dev.cast()?;
            let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let item: GraphicsCaptureItem = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForWindow(owner)?;
            let taken = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, taken)?;
            let alive = Arc::new(AtomicBool::new(true));
            let a = alive.clone();
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                if a.load(Ordering::Relaxed) {
                    wake();
                }
                Ok(())
            }))?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            session.SetIsBorderRequired(false)?; // before Windows 11 there is a yellow frame: no dark look there
            let wnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP,
                class,
                PCWSTR::null(),
                WS_POPUP | WS_DISABLED,
                0,
                0,
                0,
                0,
                Some(owner),
                None,
                None,
                None,
            )?;
            crate::win::no_transitions(wnd.0);
            crate::preview::above_owner(wnd, owner);
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 8,
                Height: 8,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let chain = dxgi.GetAdapter()?.GetParent::<IDXGIFactory2>()?.CreateSwapChainForComposition(&dev, &desc, None)?;
            let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = comp.CreateTargetForHwnd(wnd, true)?;
            let visual = comp.CreateVisual()?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            comp.Commit()?;
            let (mut vs, mut ps, mut cb) = (None, None, None);
            dev.CreateVertexShader(&compile(s!("vs"), s!("vs_4_0"))?, None, Some(&mut vs))?;
            dev.CreatePixelShader(&compile(s!("ps"), s!("ps_4_0"))?, None, Some(&mut ps))?;
            let d = D3D11_BUFFER_DESC { ByteWidth: std::mem::size_of::<Params>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            dev.CreateBuffer(&d, None, Some(&mut cb))?;
            // not 60 pictures a second but as many as the monitor shows (Windows 11 24H2; before it stays 60)
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { duration: 10_000 });
            session.StartCapture()?;
            let none = windows::core::Error::empty;
            Ok(Dark {
                wnd,
                owner,
                dev,
                ctx,
                rt,
                pool,
                session,
                taken,
                src: None,
                chain,
                size: (8, 8),
                vs: vs.ok_or_else(none)?,
                ps: ps.ok_or_else(none)?,
                cb: cb.ok_or_else(none)?,
                last: None,
                read: None,
                kinds: None,
                _comp: (comp, target, visual),
                alive,
                shown: None,
            })
        }
    }

    /// Draw the newest picture over `r` (pixels of the owner's client area). True — the layer is on the screen.
    pub fn draw(&mut self, r: [i32; 4], holes: &[[i32; 4]], back: u32, doc: Doc) -> Result<bool> {
        let (w, h) = ((r[2] - r[0]).max(1) as u32, (r[3] - r[1]).max(1) as u32);
        unsafe {
            let mut fresh = false;
            #[cfg(debug_assertions)]
            let mut stamp = 0i64;
            while let Ok(f) = self.pool.TryGetNextFrame() {
                let now = f.ContentSize()?;
                let tex: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
                if now != self.taken {
                    self.taken = now;
                    let _ = f.Close();
                    self.pool.Recreate(&self.rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, now)?;
                    continue;
                }
                // a copy: the frame goes back to Windows at once
                let mut d = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut d);
                (d.BindFlags, d.MiscFlags, d.CPUAccessFlags, d.Usage) = (D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, 0, D3D11_USAGE_DEFAULT);
                let mut copy = None;
                self.dev.CreateTexture2D(&d, None, Some(&mut copy))?;
                let copy = copy.ok_or(windows::core::Error::empty())?;
                self.ctx.CopyResource(&copy, &tex);
                let mut v = None;
                self.dev.CreateShaderResourceView(&copy, None, Some(&mut v))?;
                self.src = v;
                #[cfg(debug_assertions)]
                {
                    stamp = f.SystemRelativeTime()?.duration;
                }
                let _ = f.Close();
                fresh = true;
            }
            // the picture begins at the visible frame of the window
            let (mut at, mut fr) = (POINT { x: r[0], y: r[1] }, RECT::default());
            let _ = ClientToScreen(self.owner, &mut at);
            DwmGetWindowAttribute(self.owner, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fr as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32)?;
            let ch = |s: u32| ((back >> s) & 255) as f32 / 255.0;
            let mut p = Params { off: [(at.x - fr.left) as f32, (at.y - fr.top) as f32], n: [holes.len().min(HOLES) as f32, (doc == Doc::Pdf) as u8 as f32],
                size: [w as f32, h as f32, 0.0, 0.0],
                back: [ch(0), ch(8), ch(16), 1.0], ..Default::default() };
            for (a, b) in p.holes.iter_mut().zip(holes) {
                *a = b.map(|v| v as f32);
            }
            let Some(src) = self.src.clone() else { return Ok(false) };
            if fresh || self.last.is_none_or(|l| l.off != p.off || l.size != p.size) {
                self.look(&src, at.x - fr.left, at.y - fr.top, w, h, doc)?;
            }
            if fresh || self.last != Some(p) || self.size != (w, h) {
                if self.size != (w, h) {
                    self.ctx.ClearState();
                    self.chain.ResizeBuffers(0, w, h, Default::default(), DXGI_SWAP_CHAIN_FLAG(0))?;
                    self.size = (w, h);
                }
                self.last = Some(p);
                let bb: ID3D11Texture2D = self.chain.GetBuffer(0)?;
                let mut rtv = None;
                self.dev.CreateRenderTargetView(&bb, None, Some(&mut rtv))?;
                self.ctx.UpdateSubresource(&self.cb, 0, None, &p as *const _ as *const _, 0, 0);
                self.ctx.OMSetRenderTargets(Some(&[rtv]), None);
                self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
                self.ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                self.ctx.VSSetShader(&self.vs, None);
                self.ctx.PSSetShader(&self.ps, None);
                self.ctx.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
                self.ctx.PSSetShaderResources(0, Some(&[Some(src), self.kinds.as_ref().map(|k| k.1.clone())]));
                self.ctx.Draw(3, 0);
                self.chain.Present(0, DXGI_PRESENT(0)).ok()?;
                // how old the picture is, 0.1 ms: with `TEKA_TRACE`
                #[cfg(debug_assertions)]
                if stamp > 0 {
                    let (mut q, mut f) = (0i64, 1i64);
                    windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut q);
                    windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut f);
                    crate::trace::step(&format!("dark frame, age {}", (q as i128 * 10_000 / f as i128) as i64 - stamp / 1000));
                }
            }
            // only when something has changed: every call woke the owner, it painted itself, that gave a new picture, and so
            // on without end — two processor cores for a document nobody touches
            let place = [at.x, at.y, w as i32, h as i32];
            if self.shown != Some(place) {
                self.shown = Some(place);
                let _ = SetWindowPos(self.wnd, None, at.x, at.y, w as i32, h as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
        Ok(true)
    }

    /// Tell photos and fills from paper (`find_kinds`) in the place of the document.
    unsafe fn look(&mut self, src: &ID3D11ShaderResourceView, x: i32, y: i32, w: u32, h: u32, doc: Doc) -> Result<()> {
        unsafe {
            let tex: ID3D11Texture2D = src.GetResource()?.cast()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            let (x, y) = (x.max(0) as u32, y.max(0) as u32);
            let (w, h) = (w.min(d.Width.saturating_sub(x)), h.min(d.Height.saturating_sub(y)));
            if w < 64 || h < 64 {
                return Ok(());
            }
            if self.read.as_ref().is_none_or(|r| (r.1, r.2) != (w, h)) {
                (d.Width, d.Height, d.BindFlags, d.MiscFlags, d.Usage, d.CPUAccessFlags) = (w, h, 0, 0, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32);
                let mut t = None;
                self.dev.CreateTexture2D(&d, None, Some(&mut t))?;
                self.read = t.map(|t| (t, w, h));
                (d.Format, d.Usage, d.CPUAccessFlags, d.BindFlags) = (DXGI_FORMAT_R8_UINT, D3D11_USAGE_DEFAULT, 0, D3D11_BIND_SHADER_RESOURCE.0 as u32);
                let (mut k, mut v) = (None, None);
                self.dev.CreateTexture2D(&d, None, Some(&mut k))?;
                let k: ID3D11Texture2D = k.ok_or(windows::core::Error::empty())?;
                self.dev.CreateShaderResourceView(&k, None, Some(&mut v))?;
                self.kinds = v.map(|v| (k, v));
            }
            let (Some((read, ..)), Some((kinds, _))) = (&self.read, &self.kinds) else { return Ok(()) };
            let part = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
            self.ctx.CopySubresourceRegion(read, 0, 0, 0, 0, &tex, 0, Some(&part));
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(read, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let stride = m.RowPitch as usize / 4;
            let px = std::slice::from_raw_parts(m.pData as *const u32, stride * (h as usize - 1) + w as usize);
            let found = find_kinds(px, stride, w as usize, h as usize, doc == Doc::Sheet);
            self.ctx.Unmap(read, 0);
            self.ctx.UpdateSubresource(kinds, 0, None, found.as_ptr() as *const _, w, 0);
            Ok(())
        }
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            unsafe {
                let _ = ShowWindow(self.wnd, SW_HIDE);
            }
        }
    }
}

impl Drop for Dark {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
        let _ = self.session.Close();
        let _ = self.pool.Close();
        unsafe {
            let _ = DestroyWindow(self.wnd);
        }
    }
}

fn light(c: u32) -> u32 {
    ((c >> 16 & 255) * 3 + (c >> 8 & 255) * 6 + (c & 255)) / 10
}

fn gray(c: u32) -> bool {
    let v = [c >> 16 & 255, c >> 8 & 255, c & 255];
    v.iter().max().unwrap() - v.iter().min().unwrap() < 18
}

/// What every point of a document belongs to: 0 — paper and ink (turned over), 1 — stays as it is: photos and dark fills
/// with light text (headings of tables and of Excel), 2 — a light coloured fill (turned over, but it is not ink).
///
/// `sheet` — Excel, whose own panels are dark: a row or a column that is mostly a panel is a panel as a whole, with its
/// buttons and rounded corners.
pub fn find_kinds(px: &[u32], stride: usize, w: usize, h: usize, sheet: bool) -> Vec<u8> {
    let at = |x: usize, y: usize| px[y * stride + x] & 0xFF_FFFF;
    let mut out = vec![0u8; w * h];
    let fill = |r: [usize; 4], v: u8, out: &mut Vec<u8>| (r[1]..r[3]).for_each(|y| out[y * w + r[0]..y * w + r[2]].fill(v));
    for r in find_photos(px, stride, w, h) {
        fill(r.map(|v| v as usize), 1, &mut out);
    }
    // A fill has one exact colour. A long run of it gives the width; up and down it goes on while a part of the row still
    // has this colour (the rest is text)
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let c = at(x, y);
            let mut e = x + 1;
            while e < w && at(e, y) == c {
                e += 1;
            }
            let len = e - x;
            if len >= 16 && out[y * w + x] == 0 && !(light(c) > 235 && gray(c)) {
                let on = |y: usize| (x..e).filter(|&x| at(x, y) == c).count() * 5 >= len;
                let (mut t, mut b) = (y, y + 1);
                while t > 0 && out[(t - 1) * w + x] == 0 && on(t - 1) {
                    t -= 1;
                }
                while b < h && on(b) {
                    b += 1;
                }
                // lines are ink
                let cut = t == 0 || b == h;
                // and so are the bars of big letters: such a "fill" is small and mostly not of its colour
                let mostly = || (t..b).map(|y| (x..e).filter(|&x| at(x, y) == c).count()).sum::<usize>() * 2 >= len * (b - t);
                let small = len < 200 && b - t < 200;
                let letter = !sheet && small && (light(c) < 120 && (len < 40 || b - t < 14 && !cut) || !mostly());
                if b - t >= if cut { 2 } else { 6 } && !letter {
                    fill([x, t, e, b], if light(c) < 120 { 1 } else { 2 }, &mut out);
                }
            }
            x = e;
        }
    }
    if sheet {
        let rows: Vec<bool> = (0..h).map(|y| out[y * w..(y + 1) * w].iter().filter(|k| **k == 1).count() * 10 > w * 6).collect();
        let cols: Vec<bool> = (0..w).map(|x| (0..h).filter(|y| out[y * w + x] == 1).count() * 10 > h * 6).collect();
        for y in 0..h {
            for x in 0..w {
                if rows[y] || cols[x] {
                    out[y * w + x] = 1;
                }
            }
        }
    }
    out
}

/// Look for photos in the picture of a document. A tile of text has one exact colour, the paper, in a large part of it; in
/// a photo nearly every point is of its own. Tiles of photos and coloured tiles next to them make one rectangle, whose
/// edges are then found to a pixel. A scanned page is a photo as well, but light and grey — it is turned over like paper.
fn find_photos(px: &[u32], stride: usize, w: usize, h: usize) -> Vec<[i32; 4]> {
    const T: usize = 16;
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Paper,
        /// One colour that is not the paper: belongs to a photo only next to one.
        Flat,
        Photo,
    }
    let at = |x: usize, y: usize| px[y * stride + x] & 0xFF_FFFF;
    let (tw, th) = (w / T, h / T);
    let mut kind = vec![Kind::Paper; tw * th];
    let mut seen: Vec<(u32, u32)> = Vec::with_capacity(64);
    for ty in 0..th {
        for tx in 0..tw {
            seen.clear();
            for y in (0..T).step_by(2) {
                for x in (0..T).step_by(2) {
                    let c = at(tx * T + x, ty * T + y);
                    match seen.iter_mut().find(|s| s.0 == c) {
                        Some(s) => s.1 += 1,
                        None => seen.push((c, 1)),
                    }
                }
            }
            let (c, n) = seen.iter().copied().max_by_key(|s| s.1).unwrap();
            kind[ty * tw + tx] = if n <= 16 && seen.len() > 5 {
                Kind::Photo
            } else if light(c) > 235 && gray(c) {
                Kind::Paper
            } else {
                Kind::Flat
            };
        }
    }
    let mut out = Vec::new();
    let mut done = vec![false; tw * th];
    for i in 0..kind.len() {
        if kind[i] != Kind::Photo || done[i] {
            continue;
        }
        let (mut stack, mut photo, mut all, mut pale) = (vec![i], 0, 0, 0);
        let (mut l, mut t, mut r, mut b) = (tw, th, 0, 0);
        done[i] = true;
        while let Some(k) = stack.pop() {
            let (x, y) = (k % tw, k / tw);
            (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
            all += 1;
            photo += (kind[k] == Kind::Photo) as u32;
            let c = at(x * T + T / 2, y * T + T / 2);
            pale += (gray(c) && light(c) > 200) as u32;
            for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                if nx < tw && ny < th && !done[ny * tw + nx] && kind[ny * tw + nx] != Kind::Paper {
                    done[ny * tw + nx] = true;
                    stack.push(ny * tw + nx);
                }
            }
        }
        let boxed = ((r - l + 1) * (b - t + 1)) as u32;
        // a rectangle filled with it, not a line of dense text, a chart or a scan
        // (at the edge of the view only a part of it is seen)
        let cut = t == 0 || b + 1 == th;
        if r - l < 2 || (b - t < 2 && !cut) || all * 10 < boxed * 7 || photo * 5 < all || pale * 2 > all {
            continue;
        }
        // (the paper right next to a photo in a PDF is a little coloured by its compression)
        let paper = |c: u32| light(c) > 215 && (c >> 16 & 255).abs_diff(c & 255) < 45;
        let (x0, x1, y0, y1) = (l * T, if r + 1 == tw { w } else { (r + 1) * T }, t * T, if b + 1 == th { h } else { (b + 1) * T });
        let row = |y: usize| (x0..x1).step_by(3).filter(|&x| paper(at(x, y))).count() * 2 < (x1 - x0) / 3;
        let col = |x: usize| (y0..y1).step_by(3).filter(|&y| paper(at(x, y))).count() * 2 < (y1 - y0) / 3;
        // inwards further: tiles of paper spoilt by the compression may have joined
        let (dx, dy) = ((x1 - x0).min(4 * T), (y1 - y0).min(4 * T));
        let top = (y0.saturating_sub(T)..y0 + dy).find(|&y| row(y)).unwrap_or(y0);
        let bottom = (y1 - dy..(y1 + T).min(h)).rev().find(|&y| row(y)).map_or(y1, |y| y + 1);
        let left = (x0.saturating_sub(T)..x0 + dx).find(|&x| col(x)).unwrap_or(x0);
        let right = (x1 - dx..(x1 + T).min(w)).rev().find(|&x| col(x)).map_or(x1, |x| x + 1);
        out.push([left as i32, top as i32, right as i32, bottom as i32]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_letters_are_ink() {
        let (w, h) = (400usize, 200usize);
        let mut px = vec![0xFFFF_FFFFu32; w * h];
        let mut bar = |x0: usize, y0: usize, x1: usize, y1: usize, c: u32| (y0..y1).for_each(|y| px[y * w + x0..y * w + x1].fill(c));
        // a letter E of a heading, 30 by 44 points, and the heading of a table with a word in it
        for r in [(20, 20, 27, 64), (20, 20, 50, 27), (20, 38, 48, 45), (20, 57, 50, 64)] {
            bar(r.0, r.1, r.2, r.3, 0xFF00_0000);
        }
        bar(100, 100, 300, 130, 0xFF1F_4E79);
        bar(120, 110, 150, 120, 0xFFFF_FFFF);
        let k = find_kinds(&px, w, w, h, false);
        assert!((0..80).all(|y| k[y * w..(y + 1) * w].iter().all(|k| *k == 0)));
        assert_eq!((k[115 * w + 105], k[115 * w + 130], k[115 * w + 290]), (1, 1, 1));
    }

    #[test]
    fn photos_among_text() {
        let (w, h) = (640usize, 480usize);
        let mut px = vec![0xFFFF_FFFFu32; w * h];
        // a photo with a flat dark corner, not on the grid of tiles
        for y in 101..301 {
            for x in 53..353 {
                let n = (x * 7919 + y * 104_729) as u32;
                px[y * w + x] = if x > 250 && y > 200 { 0xFF10_3040 } else { 0xFF00_0000 | ((40 + n % 90) << 16) | ((60 + n / 7 % 90) << 8) | (90 + n / 13 % 90) };
            }
        }
        // lines of text
        for y in (330..460).filter(|y| y % 16 < 9) {
            for x in (20..600).filter(|x| (x * 31 + y * 17) % 5 < 2) {
                px[y * w + x] = 0xFF20_2020;
            }
        }
        // a flat heading of a table
        for y in 20..50 {
            px[y * w + 20..y * w + 600].fill(0xFF1F_4E79);
        }
        assert_eq!(find_photos(&px, w, w, h), [[53, 101, 353, 301]]);
        let k = find_kinds(&px, w, w, h, false);
        let kind = |x: usize, y: usize| k[y * w + x];
        assert_eq!((kind(60, 110), kind(340, 280), kind(52, 110), kind(60, 100)), (1, 1, 0, 0), "the photo to a pixel");
        assert_eq!((kind(20, 20), kind(599, 49), kind(30, 340), kind(5, 5)), (1, 1, 0, 0), "the heading, text, paper");
        // a yellow highlight with text, and a line
        for y in 60..80 {
            px[y * w + 100..y * w + 200].fill(0xFFFF_FF00);
        }
        (64..76).for_each(|y| (100..200).step_by(3).for_each(|x| px[y * w + x] = 0xFF00_0000));
        px[90 * w + 20..90 * w + 600].fill(0xFF00_0000);
        let k = find_kinds(&px, w, w, h, false);
        assert_eq!((k[60 * w + 100], k[70 * w + 100], k[79 * w + 199], k[90 * w + 300]), (2, 2, 2, 0));
        // a scanned page: noisy but pale
        for y in 0..h {
            for x in 0..w {
                px[y * w + x] = 0xFF00_0000 | (0x01_0101 * (225 + ((x * 7919 + y * 104_729) % 29) as u32));
            }
        }
        assert!(find_photos(&px, w, w, h).is_empty());
    }
}
