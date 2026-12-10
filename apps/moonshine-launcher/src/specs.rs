//! Reads the PC the launcher runs on: processor (name, cores, threads),
//! installed memory and the graphics card with the most dedicated memory
//! (DXGI). The screen size comes from the window (`main.rs`).

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformation, GlobalMemoryStatusEx, MEMORYSTATUSEX, RelationProcessorCore,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION,
};
use windows::core::w;

use crate::auto::{Gpu, Specs};

pub fn read(screen: Option<(u32, u32)>) -> Specs {
    let threads = std::thread::available_parallelism().map_or(0, |n| n.get() as u32);
    Specs {
        cpu: cpu_name().unwrap_or_else(|| "Unknown processor".into()),
        cores: physical_cores().unwrap_or(threads),
        threads,
        ram_mb: ram_mb(),
        gpu: best_gpu(),
        screen,
    }
}

fn cpu_name() -> Option<String> {
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: `buf` is `size` bytes and outlives the call.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if err.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..len]);
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

fn physical_cores() -> Option<u32> {
    let mut len = 0u32;
    // SAFETY: a size query (no buffer).
    let _ = unsafe { GetLogicalProcessorInformation(None, &mut len) };
    let n = len as usize / size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION>();
    if n == 0 {
        return None;
    }
    let mut info = vec![SYSTEM_LOGICAL_PROCESSOR_INFORMATION::default(); n];
    // SAFETY: `info` holds `len` bytes.
    unsafe { GetLogicalProcessorInformation(Some(info.as_mut_ptr()), &mut len) }.ok()?;
    let cores = info
        .iter()
        .filter(|i| i.Relationship == RelationProcessorCore)
        .count() as u32;
    (cores > 0).then_some(cores)
}

fn ram_mb() -> u64 {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` is a MEMORYSTATUSEX with its length set.
    match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) => m.ullTotalPhys / (1024 * 1024),
        Err(_) => 0,
    }
}

fn best_gpu() -> Option<Gpu> {
    // SAFETY: plain DXGI factory creation and adapter enumeration.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut best: Option<Gpu> = None;
    for i in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(i) }) else {
            break;
        };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        let gpu = Gpu {
            name: String::from_utf16_lossy(&desc.Description[..len])
                .trim()
                .to_string(),
            vendor: desc.VendorId,
            vram_mb: desc.DedicatedVideoMemory as u64 / (1024 * 1024),
        };
        if best.as_ref().is_none_or(|b| gpu.vram_mb > b.vram_mb) {
            best = Some(gpu);
        }
    }
    best
}
