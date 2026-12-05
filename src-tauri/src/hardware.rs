//! Perfil del equipo: cuánta memoria tiene. Con eso Coma elige su cerebro y
//! cuánto contexto reservar, para no comerse la RAM de quien trabaja con un
//! portátil de 8 GB.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Menos de 12 GB: cerebro pequeño (~1,2 GB mientras habla).
    Low,
    /// 12 GB o más: cerebro mediano (~2,2 GB mientras habla).
    Mid,
    /// 16 GB o más y una gráfica con 6 GB propios o más: el que redacta es
    /// el de 4B, en la gráfica (la RAM del sistema casi no se toca).
    High,
}

#[derive(Clone, Copy, Debug)]
pub struct Profile {
    pub ram_gb: f32,
    /// Memoria propia de la gráfica más grande (0 si es integrada o no hay).
    pub vram_gb: f32,
    pub tier: Tier,
}

impl Profile {
    /// `gpu`: se permite usar la gráfica (no está en «solo CPU»).
    pub fn detect(gpu: bool) -> Self {
        let ram_gb = total_ram_bytes().map(|b| b as f32 / 1_073_741_824.0).unwrap_or(8.0);
        let vram_gb = if gpu { dedicated_vram_bytes().map(|b| b as f32 / 1_073_741_824.0).unwrap_or(0.0) } else { 0.0 };
        Self { ram_gb, vram_gb, tier: tier_with_gpu(ram_gb, vram_gb) }
    }

    /// Ventana de contexto: de sobra para una pantalla de texto y varias
    /// preguntas, sin reservar memoria que no se va a usar.
    pub fn context(&self) -> u32 {
        match self.tier {
            Tier::Low => 4096,
            Tier::Mid | Tier::High => 8192,
        }
    }
}

pub fn tier_for(ram_gb: f32) -> Tier {
    // Un "16 GB" reporta algo menos (memoria reservada por la gráfica).
    if ram_gb >= 12.0 { Tier::Mid } else { Tier::Low }
}

/// Con una gráfica de verdad y RAM de sobra, el cerebro grande.
pub fn tier_with_gpu(ram_gb: f32, vram_gb: f32) -> Tier {
    match tier_for(ram_gb) {
        Tier::Mid if ram_gb >= 15.0 && vram_gb >= 5.5 => Tier::High,
        t => t,
    }
}

/// La gráfica con más memoria propia (DXGI). Las integradas tienen poca o
/// ninguna, así que no cuentan.
#[cfg(windows)]
fn dedicated_vram_bytes() -> Option<u64> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut best = 0u64;
    for i in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else { break };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else { continue };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        best = best.max(desc.DedicatedVideoMemory as u64);
    }
    Some(best)
}

#[cfg(not(windows))]
fn dedicated_vram_bytes() -> Option<u64> {
    None
}

#[cfg(windows)]
fn total_ram_bytes() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut s = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut s) }.ok()?;
    Some(s.ullTotalPhys)
}

#[cfg(target_os = "macos")]
fn total_ram_bytes() -> Option<u64> {
    unsafe extern "C" {
        fn sysctlbyname(name: *const i8, old: *mut std::ffi::c_void, oldlen: *mut usize, new: *mut std::ffi::c_void, newlen: usize) -> i32;
    }
    let mut value: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    let rc = unsafe { sysctlbyname(c"hw.memsize".as_ptr(), &mut value as *mut u64 as *mut _, &mut len, std::ptr::null_mut(), 0) };
    (rc == 0).then_some(value)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn total_ram_bytes() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = info.lines().find(|l| l.starts_with("MemTotal:"))?.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_gigs_get_the_small_brain() {
        assert_eq!(tier_for(7.8), Tier::Low);
        assert_eq!(tier_for(15.7), Tier::Mid);
        assert_eq!(tier_for(32.0), Tier::Mid);
    }

    #[test]
    fn detects_some_memory() {
        assert!(Profile::detect(true).ram_gb > 0.5);
    }

    #[test]
    fn a_real_gpu_gets_the_big_brain() {
        assert_eq!(tier_with_gpu(31.8, 8.0), Tier::High);
        assert_eq!(tier_with_gpu(15.7, 6.0), Tier::High);
        assert_eq!(tier_with_gpu(15.7, 0.5), Tier::Mid);
        assert_eq!(tier_with_gpu(7.8, 12.0), Tier::Low);
    }
}
